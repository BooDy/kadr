# Numbered Web Pagination & Deep-Link Video/Item URLs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace every `"Load More"` control in the Web UI with numbered page navigation (`<PaginationBar />` + `?page=N` URL query parameters backed by exact `total_count` across all widget macros) and give every media item (`/items/:id`), video playback stream (`/watch/:id`), and top-level screen a clean HTML5 URL using real `<a href="...">` anchors (`<SpaLink />`) so users can open any video or item in a new browser tab cleanly.

**Architecture:** First, extend `kadr-storage` and `kadr-server` so every paginated `QueryMacro` (`RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` alongside `LibraryItems`, `CustomQuery`, `Favorites`, and `PlaylistItems`) returns an exact `Some(total_count)`, `403 LIBRARY_LOCKED` responses include `library_id` (while `403 LIBRARY_FORBIDDEN` remains zero-leak), and `mount_web_serving` guards unmatched `/api/*` paths with a `404` JSON handler ahead of the SPA `index.html` fallback. On the frontend, build a zero-dependency HTML5 History router (`web/src/router/{routes.ts,history.ts,SpaLink.tsx,index.ts}`) + reusable `<PaginationBar />` (`web/src/components/common/PaginationBar.tsx`), replace `"Load More"` with single-page slice loading across `GridWidget`, `DenseListWidget`, `FavoritesScreen`, and `FolderBrowser`, convert cards and Play actions to accessible stretched-link `<SpaLink>` anchors, and wire deep-link routing, post-login URL preservation, and private-library PIN unlock recovery in `App.tsx`.

**Tech Stack:** Rust (`kadr-storage`, `kadr-server`, `axum`, `rusqlite`), React 19, TypeScript, Vite 6, Tailwind CSS, Vitest, HTML5 History API (`pushState`, `replaceState`, `popstate`, `useSyncExternalStore`).

## Global Constraints

- **Zero New Dependencies & Zero Schema Migrations:** Do NOT add any crates to `Cargo.toml` / `Cargo.lock`, any npm packages to `web/package.json` / `web/package-lock.json` (do NOT install `react-router`), or any SQL files to `crates/kadr-storage/src/migrations/`.
- **Formatting & Lint Gates:** Every Rust change MUST pass `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` with 0 warnings; every TypeScript/React change MUST pass `npm --prefix web run build` (`tsc -b && vite build`).
- **Valid HTML5 Anchor Semantics:** Never nest `<button>` elements inside `<a>` elements (or `<a>` inside `<button>`). On cards that have secondary overlay buttons (`FavoriteButton`, `WatchStateButton`, or a separate `Play` link), use the stretched-link pattern (`<div className="group relative ...">` container with `<SpaLink href="/items/..." className="... after:absolute after:inset-0 after:z-10">` and overlay controls at `relative z-20`).
- **Zero-Leak RBAC Precedence:** `403 LIBRARY_FORBIDDEN` (`LibraryDenial::Forbidden`) MUST always be checked before `403 LIBRARY_LOCKED` and MUST NEVER include `library_id` in its JSON body; only `403 LIBRARY_LOCKED` (`LibraryDenial::Locked` for users permitted to access that library) may include `"library_id"`.
- **Zero `"Load More"` Buttons Remaining:** After Task 3, `GridWidget`, `DenseListWidget`, and `FavoritesScreen` must use `<PaginationBar />` with single-page slice replacement (`offset = (page - 1) * pageSize`) and have zero `"Load More"` buttons.

---

### File Map

- **Task 1 (Backend — `kadr-storage` & `kadr-server`):**
  - Modify: `crates/kadr-storage/src/repos/widget_queries.rs` — add `find_recently_added_paginated_with_count_for_user_with_access`, `find_top_rated_paginated_with_count_for_user_with_access`, and `find_by_genre_paginated_with_count_for_user_with_access` returning `Result<(Vec<MediaItem>, u64)>`.
  - Modify: `crates/kadr-storage/src/repos/media_item_repo.rs` — expose the 3 `*_with_count_for_user_with_access` wrapper methods on `MediaItemRepository`.
  - Modify: `crates/kadr-server/src/resolver/resolver.rs` — populate exact `Some(total)` on `RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` in both initial screen hydration (`resolve_widget_node_for_user_with_access` / `resolve_binding_for_user_with_access`) and paginated `resolve_widget_data_with_access` (including `Some(0)` when `effective_library_id` is inaccessible for paginated list macros).
  - Modify: `crates/kadr-server/src/api/access_guard.rs` — add `LibraryDenial::into_api_error_with_library_id(self, library_id: &str)` so `verify_library_id_access` and `verify_optional_user_asset_library_access` include `"library_id": library_id` on `LibraryDenial::Locked` (never on `Forbidden`).
  - Modify: `crates/kadr-server/src/api/mod.rs` — in `mount_web_serving` (or router fallback), ensure unmatched `/api` and `/api/{*path}` requests return `404` JSON `{"error": "Not found"}` rather than `200 OK` `index.html`.
  - Modify: `crates/kadr-server/tests/widget_resolver_test.rs` & `tests/e2e_web_serving_test.rs` — tests for `total_count` across all macros, `library_id` on `403 LIBRARY_LOCKED` vs omitted on `403 LIBRARY_FORBIDDEN`, and SPA deep-link `index.html` serving vs `/api/v1/unknown` `404` JSON.
- **Task 2 (Frontend Primitives — HTML5 Router, `<SpaLink />`, `<PaginationBar />` & `api.getWidgetDataPage`):**
  - Modify: `web/src/api/client.ts` & `web/src/api/client.test.ts` — add `api.getWidgetDataPage(...) -> Promise<WidgetDataResponse>` (preserving `api.getWidgetData(...) -> Promise<CardViewModel[]>`).
  - Create: `web/src/router/routes.ts` — `AppRoute` discriminated union, `parseAppRoute`, `formatAppRoute`, `buildItemHref`, `buildWatchHref`, `buildLibraryHref`, `buildFavoritesHref`, `buildPlaylistHref`.
  - Create: `web/src/router/history.ts` — `useAppLocation`, `useAppRoute`, `navigateToHref`, `navigateToRoute`, `hasInTabNavigationHistory`, `resetHistoryTrackingForTests`.
  - Create: `web/src/router/SpaLink.tsx` — `<SpaLink>` genuine `<a>` component with `isPlainLeftClick` modifier pass-through.
  - Create: `web/src/router/index.ts` — clean barrel exports.
  - Create: `web/src/components/common/PaginationBar.tsx` — `buildPaginationTokens` + accessible `<PaginationBar />` supporting both `<SpaLink>` `getPageHref` and `<button>` callbacks.
  - Create: `web/src/router/router.test.tsx` & `web/src/components/common/PaginationBar.test.tsx` — comprehensive unit tests.
- **Task 3 (Numbered Pagination & Stretched-Link `<SpaLink>` Cards Across Browse, Favorites & Folder Views):**
  - Modify: `web/src/components/browse/GridWidget.tsx` & `web/src/components/browse/GridWidget.test.tsx` — replace `"Load More"` with 1-based page-slice loading via `api.getWidgetDataPage` + `<PaginationBar />`, and render stretched-link `<SpaLink href="/items/:id">` cards.
  - Modify: `web/src/components/browse/DenseListWidget.tsx` & `web/src/components/browse/DenseListWidget.test.tsx` — replace `"Load More"` with 1-based page-slice loading + `<PaginationBar />`, `<SpaLink href="/items/:id">` row link, and `<SpaLink href="/watch/:id">` Play link.
  - Modify: `web/src/components/favorites/FavoritesScreen.tsx` & `web/src/components/favorites/FavoritesScreen.test.tsx` — replace `"Load More"` (`PAGE_SIZE = 24`) with 1-based page-slice loading + `<PaginationBar />` (supporting controlled/URL `page`, `itemType`, `sort` props + out-of-range page clamping) and stretched-link `<SpaLink href="/items/:id">` poster cards.
  - Modify: `web/src/components/browse/FolderBrowser.tsx` & `web/src/components/browse/FolderBrowser.test.tsx` — add 48-item numbered `<PaginationBar />`, stretched-link `<SpaLink href="/items/:id">` on indexed media cards, and `<SpaLink href="/watch/:id">` on indexed Play buttons.
  - Modify: `web/src/components/browse/CarouselWidget.tsx`, `web/src/components/browse/SpotlightWidget.tsx`, `web/src/components/browse/BrowseScreen.tsx` (+ tests) — stretched-link `<SpaLink href="/items/:id">` on carousel cards, `<SpaLink href="/watch/:id">` & `<SpaLink href="/items/:id">` on Spotlight CTAs, and URL `?page=N` + `getPageHref` wiring in `BrowseScreen`.
- **Task 4 (Deep-Link Video/Item Routing across `App.tsx`, `ItemDetailsModal`, `CinemaPlayer`, `Playlists`, `GlobalSearch` & Docs):**
  - Modify: `web/src/components/browse/ItemDetailsModal.tsx` (+ `ItemDetailsModal.test.tsx`) — render primary *Play* / *Resume* CTA and `EpisodeCard` Play thumbnail/button as `<SpaLink href="/watch/:id">`, and surface `onLibraryLocked?: (libraryId: string) => void` when `getItemDetails` fails with `403 LIBRARY_LOCKED`.
  - Modify: `web/src/components/playlists/PlaylistDetailView.tsx`, `web/src/components/playlists/PlaylistsScreen.tsx`, `web/src/components/search/GlobalSearchModal.tsx` (+ tests) — `<SpaLink href="/playlists/:id">` on playlist cards, `<SpaLink href="/watch/:id?playlist=:pid">` / `<SpaLink href="/items/:id">` on playlist tracks, and `<SpaLink href="/items/:id">` on Global Search results.
  - Modify: `web/src/components/player/CinemaPlayer.tsx` (+ `CinemaPlayer.test.tsx`) — add `onLibraryLocked?: (libraryId: string) => void` detection when `createPlaybackSession` or `getItemDetails` returns `403 LIBRARY_LOCKED`.
  - Modify: `web/src/App.tsx` & `web/src/App.test.tsx` — full two-way HTML5 route sync (`/` / `/libraries/:id` / `/favorites` / `/playlists` / `/playlists/:id` / `/studio` / `/admin` / `/items/:id` / `/watch/:id`), `<SpaLink>` top-bar nav tabs, background browse preservation vs. fresh-tab standalone `/items/:id` & `/watch/:id` boot, `?playlist=:id` queue hydration in fresh tabs, post-login deep-link preservation, and automatic private-library `PinKeypad` unlock recovery on `403 LIBRARY_LOCKED`.
  - Modify: `README.md` & `docs/CLIENT_GUIDE.md` — document Web deep-link URLs (`/items/:id`, `/watch/:id`, `?page=N`), numbered pagination, `total_count` across all widget macros, and `library_id` on `403 LIBRARY_LOCKED`.

---

### Task 1: Backend `total_count` Parity Across All Widget Macros, `LIBRARY_LOCKED` `library_id` Hint & `/api/*` 404 Guard

**Files:**
- Modify: `crates/kadr-storage/src/repos/widget_queries.rs`
- Modify: `crates/kadr-storage/src/repos/media_item_repo.rs`
- Modify: `crates/kadr-server/src/resolver/resolver.rs`
- Modify: `crates/kadr-server/src/api/access_guard.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Modify: `crates/kadr-server/tests/widget_resolver_test.rs`
- Modify: `tests/e2e_web_serving_test.rs`

**Interfaces:**
- Produces:
  - `MediaItemRepository::find_recently_added_paginated_with_count_for_user_with_access(&self, library_id: Option<&str>, user_id: Option<&str>, limit: u32, offset: u32, access: &LibraryAccessEnvelope, filters: Option<&WidgetFilterConfig>) -> Result<(Vec<MediaItem>, u64)>`
  - `MediaItemRepository::find_top_rated_paginated_with_count_for_user_with_access(&self, library_id: Option<&str>, user_id: Option<&str>, limit: u32, offset: u32, access: &LibraryAccessEnvelope, filters: Option<&WidgetFilterConfig>) -> Result<(Vec<MediaItem>, u64)>`
  - `MediaItemRepository::find_by_genre_paginated_with_count_for_user_with_access(&self, genre: &str, library_id: Option<&str>, user_id: Option<&str>, limit: u32, offset: u32, access: &LibraryAccessEnvelope, filters: Option<&WidgetFilterConfig>) -> Result<(Vec<MediaItem>, u64)>`
  - `WidgetResolver::resolve_widget_data_with_access` & initial screen hydration returning `Some(total_count)` for `RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` (in addition to `LibraryItems`, `CustomQuery`, `Favorites`, `PlaylistItems`).
  - `LibraryDenial::into_api_error_with_library_id(self, library_id: &str) -> (StatusCode, Json<serde_json::Value>)` returning `{"error":"LIBRARY_LOCKED","code":"LIBRARY_LOCKED","library_id":"<id>"}` for `Locked` and `{"error":"LIBRARY_FORBIDDEN","code":"LIBRARY_FORBIDDEN"}` (NO `library_id`) for `Forbidden`.
  - `mount_web_serving`: serves `index.html` for `/items/42`, `/watch/42`, `/libraries/movies`, `/favorites`, etc., while returning `404` JSON `{"error":"Not found"}` for unmatched `/api` or `/api/{*path}` URIs.

- [ ] **Step 1: Write failing tests in `widget_resolver_test.rs` and `e2e_web_serving_test.rs`**

1. In `crates/kadr-server/tests/widget_resolver_test.rs`, add a test `paginated_macros_populate_exact_total_count_across_recently_added_top_rated_genre_and_continue_watching` seeding 5 movies (with ratings, `"Sci-Fi"` genre on 4 of them, and 3 `in_progress` playback states) and asserting that `resolve_widget_data` with `limit: 2, offset: 0` and `offset: 2` returns:
   - `RecentlyAdded` $\to$ `total_count == Some(5)`, `next_cursor == Some("2")`
   - `TopRated` $\to$ `total_count == Some(5)`, `next_cursor == Some("2")`
   - `GenreShelf { genre: "Sci-Fi" }` $\to$ `total_count == Some(4)`, `next_cursor == Some("2")`
   - `ContinueWatching` $\to$ `total_count == Some(3)`, `next_cursor == Some("2")`
2. In `tests/e2e_web_serving_test.rs`, extend `test_milestone_5_web_serving_and_api_integration_e2e` (or add a dedicated `#[tokio::test] async fn test_spa_deep_links_and_api_404_isolation_and_locked_library_id_hint()`) asserting:
   - `GET /items/42`, `GET /watch/42`, `GET /libraries/movies`, and `GET /favorites` each return `200 OK` with `index.html` (`<div id="root"></div>`).
   - `GET /api/v1/nonexistent-endpoint` returns `404 Not Found` with JSON `{"error": "Not found"}` (NOT `200 OK` HTML).
   - Fetching `GET /api/v1/items/{private_item_id}/details` as an authorized user without an unlock token returns `403` JSON with `"code": "LIBRARY_LOCKED"` and `"library_id": "<private_lib_id>"`, whereas fetching it as a `Standard` user whose `allowed_library_ids` excludes `<private_lib_id>` returns `403` JSON with `"code": "LIBRARY_FORBIDDEN"` and **no** `"library_id"` field.

- [ ] **Step 2: Run the new tests to verify they fail**

Run:
```bash
cargo test -p kadr-server --test widget_resolver_test paginated_macros_populate_exact_total_count
cargo test -p kadr-server --test e2e_web_serving_test
```
Expected: FAIL (`total_count` is `None` on `RecentlyAdded`/`TopRated`/`GenreShelf`/`ContinueWatching`, `/api/v1/nonexistent-endpoint` returns `200` `index.html`, and `LIBRARY_LOCKED` omits `library_id`).

- [ ] **Step 3: Implement count-paired widget queries, `WidgetResolver` `total_count`, `LIBRARY_LOCKED` `library_id`, and `/api/*` 404 guard**

1. **`crates/kadr-storage/src/repos/widget_queries.rs` & `media_item_repo.rs`:**
   - Refactor `find_recently_added_paginated_for_user_with_access`, `find_top_rated_paginated_for_user_with_access`, and `find_by_genre_paginated_for_user_with_access` so each delegates to its new `*_with_count_for_user_with_access` method (returning `Ok(items)` for backwards compatibility while `*_with_count_for_user_with_access` executes `SELECT COUNT(*) FROM media_items m JOIN libraries l ON m.library_id = l.id {playback_join} WHERE {where_body}` in the same pooled connection interaction before `SELECT {SELECT_JOINED_COLUMNS} ... LIMIT ? OFFSET ?`, identical to how `find_by_library_paginated_for_user_with_access` and `find_custom_paginated_with_access` work).
   - Expose all three `*_with_count_for_user_with_access` methods on `MediaItemRepository` in `crates/kadr-storage/src/repos/media_item_repo.rs`.

2. **`crates/kadr-server/src/resolver/resolver.rs`:**
   - Make sure both screen hydration (`resolve_screen_*` / `resolve_binding_*` — check every place where `Grid` and `DenseList` `total_count` and `next_cursor` are populated!) and `resolve_widget_data_with_access` use the `*_with_count_for_user_with_access` methods for `RecentlyAdded`, `TopRated`, and `GenreShelf`, returning `Some(total)` and `has_more = (offset as u64 + cards.len() as u64) < total`.
   - For `QueryMacro::ContinueWatching`: batch-load `all_items = self.media_repo.get_by_ids(&all_ids).await?` for the user's `ContinueWatching` states, filter states in order using `is_item_matching_filters_with_access` (which checks both `access` and `binding.filters` + `effective_library_id`), compute `let total = matching_pairs.len() as u64;`, slice `.skip(offset as usize).take(binding.limit as usize)`, batch-hydrate `favorited_ids` only for the sliced page IDs, compute `has_more = (offset as u64 + cards.len() as u64) < total`, and return `Ok((cards, next_cursor, Some(total)))`.
   - Also update the early inaccessible-library short-circuit at the top of `resolve_widget_data_with_access` so `RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` also return `Some(0)` alongside `LibraryItems`, `CustomQuery`, `Favorites`, and `PlaylistItems` (only `SpotlightItem` and `ItemDetails` return `None` for `total_count`).

3. **`crates/kadr-server/src/api/access_guard.rs`:**
   - Add:
     ```rust
     pub fn into_api_error_with_library_id(
         self,
         library_id: &str,
     ) -> (StatusCode, Json<serde_json::Value>) {
         match self {
             Self::Forbidden => self.into_api_error(),
             Self::Locked => (
                 StatusCode::FORBIDDEN,
                 Json(serde_json::json!({
                     "error": "LIBRARY_LOCKED",
                     "code": "LIBRARY_LOCKED",
                     "library_id": library_id,
                 })),
             ),
         }
     }
     ```
   - Update `verify_library_id_access` and `verify_optional_user_asset_library_access` in `access_guard.rs` to map `check_user_library_access` / `check_optional_user_asset_access` errors with `|d| d.into_api_error_with_library_id(&lib.id)`.

4. **`crates/kadr-server/src/api/mod.rs`:**
   - Add explicit unmatched `/api` fallback routes on the Axum router (or inside `mount_web_serving` before `.fallback_service(serve_dir)`):
     ```rust
     async fn api_not_found() -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
         (
             axum::http::StatusCode::NOT_FOUND,
             axum::Json(serde_json::json!({ "error": "Not found" })),
         )
     }
     ```
     Register `.route("/api", axum::routing::any(api_not_found))` and `.route("/api/{*path}", axum::routing::any(api_not_found))` so Axum matches any unrouted `/api/...` request to `404` JSON while `fallback_service(serve_dir)` continues serving static files and SPA `index.html` for all non-`/api` browser paths (`/items/42`, `/watch/42`, `/libraries/movies`, etc.). *(Verify no existing route registration conflicts with `/api/{*path}` in Axum 0.8; if Axum 0.8 rejects overlapping wildcard routes when specific `/api/v1/...` routes exist, handle `/api` prefix check cleanly inside a custom fallback service/handler wrapping `ServeDir` in `mount_web_serving`!)*

- [ ] **Step 4: Run formatting, clippy, and backend tests**

Run:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p kadr-storage --test widget_queries_test
cargo test -p kadr-server --test widget_resolver_test --test e2e_web_serving_test --test jwt_test --test private_library_routes_test
```
Expected: PASS with 0 warnings.

- [ ] **Step 5: Commit Task 1**

```bash
git add crates/kadr-storage/src/repos/widget_queries.rs crates/kadr-storage/src/repos/media_item_repo.rs crates/kadr-server/src/resolver/resolver.rs crates/kadr-server/src/api/access_guard.rs crates/kadr-server/src/api/mod.rs crates/kadr-server/tests/widget_resolver_test.rs tests/e2e_web_serving_test.rs
git commit -m "feat(server,storage): populate total_count across all widget macros and harden SPA deep-link routing"
```

---

### Task 2: Frontend HTML5 History Router, `<SpaLink />`, `<PaginationBar />` & `api.getWidgetDataPage`

**Files:**
- Modify: `web/src/api/client.ts`
- Modify: `web/src/api/client.test.ts`
- Create: `web/src/router/routes.ts`
- Create: `web/src/router/history.ts`
- Create: `web/src/router/SpaLink.tsx`
- Create: `web/src/router/index.ts`
- Create: `web/src/components/common/PaginationBar.tsx`
- Create: `web/src/router/router.test.tsx`
- Create: `web/src/components/common/PaginationBar.test.tsx`

**Interfaces:**
- Consumes: `WidgetDataResponse`, `TargetDevice`, `FavoritesFilterType`, `FavoritesSort` (`web/src/types/index.ts`).
- Produces:
  - `api.getWidgetDataPage(widgetId: string, page?: number, limit?: number, sort?: string, screenId?: string, targetDevice?: TargetDevice): Promise<WidgetDataResponse>`
  - `AppRoute` (`home` | `library` | `favorites` | `playlists` | `studio` | `admin` | `item` | `watch`)
  - `parseAppRoute(pathname: string, search?: string): AppRoute`
  - `formatAppRoute(route: AppRoute): string`
  - `buildItemHref(itemId: number): string` (`/items/${itemId}`)
  - `buildWatchHref(itemId: number, playlistId?: string | null): string` (`/watch/${itemId}` or `/watch/${itemId}?playlist=...`)
  - `buildLibraryHref(libraryId: string, opts?: { page?: number; viewMode?: 'catalog' | 'folders'; folderPath?: string }): string`
  - `buildFavoritesHref(opts?: { page?: number; itemType?: FavoritesFilterType; sort?: FavoritesSort }): string`
  - `buildPlaylistHref(playlistId?: string | null): string`
  - `navigateToHref(href: string, opts?: { replace?: boolean }): void`
  - `navigateToRoute(route: AppRoute, opts?: { replace?: boolean }): void`
  - `useAppRoute(): AppRoute`, `useAppLocation(): { pathname: string; search: string }`, `canNavigateBackInTab(): boolean`, `resetHistoryTrackingForTests(): void`
  - `<SpaLink href={string} replace?: boolean ... />` (exports `isPlainLeftClick`)
  - `<PaginationBar currentPage={number} totalItems={number} pageSize={number} loading?: boolean onPageChange={(page: number) => void} getPageHref?: (page: number) => string itemLabel?: string />` + `buildPaginationTokens(currentPage: number, totalPages: number): Array<number | 'ellipsis'>`

- [ ] **Step 1: Write failing unit tests for `api.getWidgetDataPage`, router codec/history/`<SpaLink>`, and `<PaginationBar>`**

1. Add a unit test in `web/src/api/client.test.ts` verifying `api.getWidgetDataPage('grid-1', 2, 24, 'title:asc', 'movies', 'web')` requests `/api/v1/widgets/grid-1/data?offset=48&limit=24&sort=title%3Aasc&screen_id=movies&target_device=web` and returns the full `{ widget_id, items, next_cursor, total_count }` object while `api.getWidgetData(...)` still returns `CardViewModel[]`.
2. Create `web/src/router/router.test.tsx` testing:
   - `parseAppRoute` & `formatAppRoute` round-trips across `/`, `/libraries/movies`, `/libraries/movies?page=3`, `/libraries/home%20videos?view=folders&folder=2026%2FTrips&page=2`, `/favorites`, `/favorites?type=movie&sort=rating%3Adesc&page=4`, `/playlists`, `/playlists/pl-abc`, `/studio`, `/admin`, `/items/42`, `/watch/42`, `/watch/42?playlist=pl-abc`, plus graceful fallback to `{ kind: 'home' }` on invalid IDs (`/items/0`, `/watch/-5`, `/items/abc`, `/unknown/path`) and clamping `?page=0` / `?page=-2` to `page: 1`.
   - `<SpaLink href="/watch/42">`:
     - Plain left-click (`button: 0`, no modifiers) calls `preventDefault()`, updates `window.location.pathname` to `/watch/42`, increments `canNavigateBackInTab()`, and updates `useAppRoute()` subscribers.
     - Modifier clicks (`ctrlKey: true`, `metaKey: true`, `shiftKey: true`, `altKey: true`), middle-click (`button: 1`), and `target="_blank"` do **not** call `preventDefault()` and do **not** mutate `window.location` in JS (allowing native browser new-tab behavior).
3. Create `web/src/components/common/PaginationBar.test.tsx` testing:
   - `buildPaginationTokens`: `totalPages <= 7` (`[1,2,3,4,5]`), near start (`1, 2, 3, 4, 5, 'ellipsis', 20`), middle (`1, 'ellipsis', 9, 10, 11, 'ellipsis', 20`), near end (`1, 'ellipsis', 16, 17, 18, 19, 20`).
   - Returns `null` when `totalItems <= pageSize` (`totalPages <= 1`).
   - Renders `"Showing 25–48 of 120 items"`, marks active page with `aria-current="page"`, disables `Previous page` on page 1 and `Next page` on the last page, invokes `onPageChange`, and renders `<a href="/favorites?page=3">` links when `getPageHref` is supplied.

- [ ] **Step 2: Run Vitest on the new test files to verify they fail**

Run: `npm --prefix web test -- --run src/router/router.test.tsx src/components/common/PaginationBar.test.tsx src/api/client.test.ts`
Expected: FAIL (`Cannot find module './routes'`, `Cannot find module './PaginationBar'`, `api.getWidgetDataPage is not a function`).

- [ ] **Step 3: Implement `api.getWidgetDataPage`, `web/src/router/*`, and `web/src/components/common/PaginationBar.tsx`**

1. **`web/src/api/client.ts`:**
   - Implement `getWidgetDataPage` returning `Promise<WidgetDataResponse>` (normalizing `items: res.items || []`), and update `getWidgetData` to `const res = await this.getWidgetDataPage(widgetId, page, limit, sort, screenId, targetDevice); return res.items;`.
2. **`web/src/router/routes.ts`:**
   - Define `AppRoute`, `VALID_FAVORITES_TYPES` (`'all' | 'movie' | 'show' | 'episode' | 'home_videos' | 'live_channel' | 'music' | 'audiobook' | 'anime'`), `VALID_FAVORITES_SORTS` (`'favorited_at:desc' | 'favorited_at:asc' | 'title:asc' | 'title:desc' | 'rating:desc' | 'release_year:desc' | 'added_at:desc'`), `parsePositiveInt`, `parsePageParam`, `parseAppRoute`, `formatAppRoute`, `buildItemHref`, `buildWatchHref`, `buildLibraryHref`, `buildFavoritesHref`, and `buildPlaylistHref`.
3. **`web/src/router/history.ts`:**
   - Track `inTabPushDepth` (incremented on `navigateToHref(..., { replace: false })`, decremented to `>= 0` on `goBackInTab()`), subscribe to `window` `'popstate'`, expose `useAppLocation()` and `useAppRoute()` via `useSyncExternalStore`, `navigateToHref`, `navigateToRoute`, `canNavigateBackInTab()`, and `resetHistoryTrackingForTests()` (also auto-syncing if a test calls `window.history.pushState` / `replaceState` directly before rendering by reading live `window.location.pathname + window.location.search` in `getSnapshot()`!).
4. **`web/src/router/SpaLink.tsx` & `web/src/router/index.ts`:**
   - Forward ref `<a ref={ref} href={href} ...>` implementing `isPlainLeftClick(e)` and calling `navigateToHref(href, { replace })` on plain left-clicks.
5. **`web/src/components/common/PaginationBar.tsx`:**
   - Cinema-themed accessible pagination component (`bg-panel`, `border-border-subtle`, active page `bg-cta text-white shadow-sm`, focus rings `focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none`, `ChevronLeft` / `ChevronRight` icons from `lucide-react`).

- [ ] **Step 4: Run tests and TypeScript check**

Run:
```bash
npm --prefix web test -- --run src/router/router.test.tsx src/components/common/PaginationBar.test.tsx src/api/client.test.ts
npm --prefix web run build
```
Expected: PASS.

- [ ] **Step 5: Commit Task 2**

```bash
git add web/src/api/client.ts web/src/api/client.test.ts web/src/router/ web/src/components/common/PaginationBar.tsx web/src/components/common/PaginationBar.test.tsx
git commit -m "feat(web): add HTML5 history router, SpaLink anchor primitive, and numbered PaginationBar"
```

---

### Task 3: Numbered Pagination & Stretched-Link `<SpaLink>` Cards Across `GridWidget`, `DenseListWidget`, `FavoritesScreen`, `FolderBrowser` & `BrowseScreen`

**Files:**
- Modify: `web/src/components/browse/GridWidget.tsx`
- Create or Modify: `web/src/components/browse/GridWidget.test.tsx`
- Modify: `web/src/components/browse/DenseListWidget.tsx`
- Modify: `web/src/components/browse/DenseListWidget.test.tsx`
- Modify: `web/src/components/favorites/FavoritesScreen.tsx`
- Modify: `web/src/components/favorites/FavoritesScreen.test.tsx`
- Modify: `web/src/components/browse/FolderBrowser.tsx`
- Modify: `web/src/components/browse/FolderBrowser.test.tsx`
- Modify: `web/src/components/browse/CarouselWidget.tsx`
- Modify: `web/src/components/browse/SpotlightWidget.tsx`
- Modify: `web/src/components/browse/BrowseScreen.tsx`
- Modify: `web/src/components/browse/BrowseScreen.test.tsx` (if present)

**Interfaces:**
- Consumes: `<SpaLink>`, `buildItemHref`, `buildWatchHref`, `buildLibraryHref`, `buildFavoritesHref` (`web/src/router`), `<PaginationBar>` (`web/src/components/common/PaginationBar`), `api.getWidgetDataPage` (`web/src/api/client`).
- Produces:
  - `GridWidgetProps`: adds optional `page?: number` (1-based), `pageSize?: number`, `onPageChange?: (page: number) => void`, `getPageHref?: (page: number) => string`. Zero `"Load More"` buttons; single-page slice loading + `<PaginationBar />`; stretched-link `<SpaLink href={buildItemHref(item.id)}>` on every card (no `<button>` nested inside `<a>`).
  - `DenseListWidgetProps`: adds optional `page?: number` (1-based), `pageSize?: number`, `onPageChange?: (page: number) => void`, `getPageHref?: (page: number) => string`. Zero `"Load More"` buttons; single-page slice loading + `<PaginationBar />`; `<SpaLink href={buildItemHref(item.id)}>` for row selection and `<SpaLink href={buildWatchHref(item.id)}>` for the row Play button.
  - `FavoritesScreenProps`: adds optional `page?: number`, `initialItemType?: FavoritesFilterType`, `initialSort?: FavoritesSort`, `onQueryChange?: (next: { page: number; itemType: FavoritesFilterType; sort: FavoritesSort }) => void`. Uses `PAGE_SIZE = 24`, single-page slice loading + `<PaginationBar getPageHref={...} />`, out-of-range page clamping, and stretched-link `<SpaLink href={buildItemHref(card.id)}>` poster cards.
  - `FolderBrowserProps`: adds optional `page?: number`, `onFolderStateChange?: (folderPath: string, page: number) => void`, `getPageHref?: (folderPath: string, page: number) => string`. Paginates `data.items` at `FOLDER_PAGE_SIZE = 48` via `<PaginationBar />`, renders stretched-link `<SpaLink href={buildItemHref(item.id)}>` and Play `<SpaLink href={buildWatchHref(item.id)}>` on indexed items (`item.id > 0`), and keeps `<button>` fallback for unindexed synthetic items (`item.id <= 0`).
  - `CarouselWidget` & `SpotlightWidget`: stretched-link `<SpaLink href={buildItemHref(item.id)}>` on carousel cards; `<SpaLink href={buildWatchHref(item.id)}>` (*Play Now*) and `<SpaLink href={buildItemHref(item.id)}>` (*More Info*) on `SpotlightWidget` (preserving `onSelectItem` / `onPlay` / `onMoreInfo` callback invocations on plain left-click so standalone widget/screen unit tests and `LayoutStudio` previews continue working seamlessly!).
  - `BrowseScreenProps`: adds optional `page?: number`, `onPageChange?: (page: number) => void`, `getPageHref?: (page: number) => string`, `onFolderStateChange?: (folderPath: string, page: number) => void`, `getFolderPageHref?: (folderPath: string, page: number) => string`, and passes `binding.limit` as `pageSize` to `GridWidget` and `DenseListWidget`.

- [ ] **Step 1: Update & write failing tests for numbered pagination and `<a href>` deep links across `GridWidget`, `DenseListWidget`, `FavoritesScreen`, and `FolderBrowser`**

1. Create `web/src/components/browse/GridWidget.test.tsx` verifying:
   - Each card renders `<a href="/items/<id>">` (no nested `<button>` inside `<a>`), plain left-click triggers `onSelectItem`, and modifier click (`ctrlKey: true`) does not prevent default.
   - When `totalCount={60}` and `pageSize={24}`, renders `<PaginationBar />` (`1`, `2`, `3`, zero `"Load More"` buttons), clicking page `2` calls `api.getWidgetDataPage(widgetId, 1, 24, ...)` and **replaces** page 1 items with page 2 items.
   - Mounting with `page={3}` fetches page index `2` (`offset = 48`) immediately.
2. Update `web/src/components/browse/DenseListWidget.test.tsx`:
   - Replace the old `"Load More"` expectation with numbered `<PaginationBar />` page-slice switching (`page 1 -> page 2` replaces items, `queryByRole('button', { name: /Load More/i })` is `null`), and assert row link `href="/items/<id>"` and Play link `href="/watch/<id>"`.
3. Update `web/src/components/favorites/FavoritesScreen.test.tsx`:
   - Update `limit: 60` assertions to `limit: 24`, replace `"Load More"` test with numbered `<PaginationBar />` (`page 1` -> `page 2` calls `offset: 24, limit: 24` and replaces the visible slice), verify out-of-range `page={4}` clamps when `total_count` only has 2 pages, and verify poster cards have `<a href="/items/<id>">`.
4. Update `web/src/components/browse/FolderBrowser.test.tsx`:
   - Verify indexed media cards (`id: 201`) have `<a href="/items/201">` and Play action `<a href="/watch/201">`, and add a test with 55 folder media items verifying `<PaginationBar />` shows 48 items on page 1 and 7 items on page 2.

- [ ] **Step 2: Run the updated component tests to verify they fail**

Run:
```bash
npm --prefix web test -- --run src/components/browse/GridWidget.test.tsx src/components/browse/DenseListWidget.test.tsx src/components/favorites/FavoritesScreen.test.tsx src/components/browse/FolderBrowser.test.tsx
```
Expected: FAIL (`Load More` still rendered instead of `Pagination` nav, cards still use `<div role="button">` instead of `<a href="/items/...">`).

- [ ] **Step 3: Implement numbered pagination & stretched-link `<SpaLink>` anchors across the browse & favorites components**

Key implementation detail for **dual callback + URL `<SpaLink>` compatibility**:
- When a component receives `onSelectItem` / `onPlayItem` (used by `BrowseScreen`, `LayoutStudio` live preview, and existing unit tests), pass an `onClick` handler to `<SpaLink>` that, on `isPlainLeftClick(e)`, calls `e.preventDefault()` and invokes `onSelectItem(item)` / `onPlayItem(item.id)` (and in Task 4, `App.tsx`'s `onPlayItem` / `onSelectItem` handlers themselves push `/watch/:id` and `/items/:id`!). That way:
  - Right-click / middle-click / `Ctrl+Click` / `Cmd+Click` **always** uses the real `<a href="/items/123">` or `<a href="/watch/123">` attribute natively in the browser (even inside Studio previews or nested modals!).
  - Plain left-click invokes the parent React handler (`onSelectItem` / `onPlayItem`) cleanly without double-pushing history entries or breaking isolated component tests!
- Ensure fallback total count inference when `totalCount` is omitted in legacy unit-test mocks: if `totalCount === undefined` and `nextCursor` is truthy (or `items.length >= effectivePageSize` when fetched unhydrated without `total_count`), compute `effectiveTotalItems = totalCount ?? (hasMore ? currentPage * effectivePageSize + 1 : (currentPage - 1) * effectivePageSize + items.length)` so `<PaginationBar>` still exposes a `Next` / page `2` button even if a mock omitted `total_count`, while using exact `totalCount` everywhere the real backend responds.

- [ ] **Step 4: Run browse & favorites test suites and production build**

Run:
```bash
npm --prefix web test -- --run src/components/browse/ src/components/favorites/
npm --prefix web run build
```
Expected: All browse & favorites test files PASS, `tsc -b && vite build` clean, zero `"Load More"` references in `web/src/`.

- [ ] **Step 5: Commit Task 3**

```bash
git add web/src/components/browse/ web/src/components/favorites/
git commit -m "feat(web): replace Load More with numbered PaginationBar and stretched-link item/watch anchors"
```

---

### Task 4: Full Deep-Link Video/Item Routing in `App.tsx`, `ItemDetailsModal`, `CinemaPlayer`, `Playlists`, `GlobalSearch` & Documentation

**Files:**
- Modify: `web/src/components/browse/ItemDetailsModal.tsx`
- Modify: `web/src/components/browse/ItemDetailsModal.test.tsx` (if present)
- Modify: `web/src/components/player/CinemaPlayer.tsx`
- Modify: `web/src/components/player/CinemaPlayer.test.tsx`
- Modify: `web/src/components/playlists/PlaylistsScreen.tsx`
- Modify: `web/src/components/playlists/PlaylistDetailView.tsx`
- Modify: `web/src/components/playlists/Playlists.test.tsx` (or matching playlist test files)
- Modify: `web/src/components/search/GlobalSearchModal.tsx`
- Modify: `web/src/components/search/GlobalSearchModal.test.tsx`
- Modify: `web/src/App.tsx`
- Modify: `web/src/App.test.tsx`
- Modify: `README.md`
- Modify: `docs/CLIENT_GUIDE.md`

**Interfaces:**
- Consumes: `web/src/router` (`useAppRoute`, `navigateToRoute`, `navigateToHref`, `canNavigateBackInTab`, `SpaLink`, `buildItemHref`, `buildWatchHref`, `buildLibraryHref`, `buildFavoritesHref`, `buildPlaylistHref`), `ApiError` (`code === 'LIBRARY_LOCKED'`, `details?.library_id`).
- Produces:
  - End-to-end browser URL routing across `/`, `/libraries/:id` (`?page=N`, `?view=folders&folder=...&page=N`), `/favorites` (`?page=N&type=...&sort=...`), `/playlists`, `/playlists/:id`, `/studio`, `/admin`, `/items/:id`, and `/watch/:id` (`?playlist=:id`).
  - `<SpaLink href="/watch/:id">` on `ItemDetailsModal` primary *Play* / *Resume* CTA, `EpisodeCard` thumbnail & play button, and `PlaylistDetailView` track play buttons; `<SpaLink href="/items/:id">` on `PlaylistDetailView` track info and `GlobalSearchModal` result rows; `<SpaLink href="/playlists/:id">` on `PlaylistsScreen` playlist cards; `<SpaLink>` on `App.tsx` top-bar navigation tabs.
  - Automatic private-library PIN prompt (`PinKeypad`) when opening `/items/:id` or `/watch/:id` in a fresh tab hits `403 LIBRARY_LOCKED` (`details.library_id`), seamlessly resuming the deep-linked item or video stream right after unlock.
  - Post-login deep-link preservation when signing in at a non-root URL (e.g. `/watch/42` or `/items/42`).

- [ ] **Step 1: Write failing deep-link & new-tab tests in `App.test.tsx` (and modal/playlist/search tests)**

Add tests in `web/src/App.test.tsx` covering:
1. **Direct new-tab boot on `/watch/42`:** Setting `window.history.replaceState(null, '', '/watch/42')` before `render(<App />)` with an authenticated user mounts `CinemaPlayer` directly for `itemId=42`; clicking `Back` / closing the player in a fresh tab navigates cleanly to `/`.
2. **Direct new-tab boot on `/items/42`:** Setting `window.history.replaceState(null, '', '/items/42')` before `render(<App />)` opens `ItemDetailsModal` for `itemId=42`, and clicking its *Play* link (`href="/watch/42"`) transitions to `/watch/42`.
3. **Unauthenticated new-tab deep-link preservation:** Booting at `/watch/42` while signed out shows `ProfileSelect`, and completing profile sign-in lands on `/watch/42` (`CinemaPlayer`) instead of resetting to `/`.
4. **Private-library PIN unlock recovery in a fresh tab (`/watch/77` or `/items/77`):** When `getItemDetails(77)` / `createPlaybackSession(77)` rejects with `new ApiError(403, 'LIBRARY_LOCKED', { code: 'LIBRARY_LOCKED', library_id: 'priv-1' }, 'LIBRARY_LOCKED')`, `App` opens `"Unlock <Private Library Name>"` `PinKeypad`, and submitting the 4-digit PIN unlocks `priv-1` and reloads `/watch/77` (or `/items/77`) automatically!
5. **In-app URL updates & numbered library/favorites URLs:** Clicking `Favorites` updates `window.location.pathname` to `/favorites`; clicking page `2` updates `window.location.search` to `?page=2`; top-bar nav tabs render `<a href="...">` links.

- [ ] **Step 2: Run `App.test.tsx` to verify the new deep-link tests fail**

Run: `npm --prefix web test -- --run src/App.test.tsx`
Expected: FAIL (`App` ignores initial `/watch/42` and `/items/42` paths and renders `home` instead).

- [ ] **Step 3: Wire `<SpaLink>` into `ItemDetailsModal`, `Playlists`, `GlobalSearchModal`, `CinemaPlayer` `onLibraryLocked`, and full route sync in `App.tsx`, plus update `README.md` & `docs/CLIENT_GUIDE.md`**

Key implementation details to keep rock-solid:
1. **`ItemDetailsModal.tsx`:**
   - Primary *Play* / *Resume* CTA (for playable items — i.e., when `details.card.media_type !== 'show'` or when `playTargetId` resolves to an episode ID!) renders `<SpaLink href={buildWatchHref(playTargetId)} onClick={...}>` so right-clicking or middle-clicking *Play* / *Resume* (even on a TV Show's *"Play S01E01"* button!) opens `/watch/<playTargetId>` directly in a new tab!
   - `EpisodeCard` thumbnail and episode play button render `<SpaLink href={buildWatchHref(episode.id)} onClick={...}>` (without nesting `<button>` inside `<a>`).
   - Add optional `onLibraryLocked?: (libraryId: string) => void` prop: in `getItemDetails(itemId)` `.catch((err) => ...)`, if `err instanceof ApiError && err.status === 403 && err.code === 'LIBRARY_LOCKED'` and `typeof (err.details as { library_id?: unknown })?.library_id === 'string'`, invoke `onLibraryLocked(libId)`. Also pass a retry trigger (e.g. `unlockRevision` or `unlockedLibraryIds` key/dep) so unlocking re-fetches `getItemDetails(itemId)` immediately.
2. **`CinemaPlayer.tsx`:**
   - Add optional `onLibraryLocked?: (libraryId: string) => void`. When `createPlaybackSession(itemId)` or `getItemDetails(itemId)` rejects with `ApiError` (`status === 403 && code === 'LIBRARY_LOCKED'` with `details.library_id`), pause/suppress generic playback error spam and call `onLibraryLocked(libraryId)`.
3. **`PlaylistsScreen.tsx`, `PlaylistDetailView.tsx`, `GlobalSearchModal.tsx`:**
   - `PlaylistsScreen`: playlist cards use stretched-link `<SpaLink href={buildPlaylistHref(pl.id)}>` (keeping edit/delete controls outside `<a>` if any).
   - `PlaylistDetailView`: track title/inspect uses `<SpaLink href={buildItemHref(item.card.id)}>` and track Play button uses `<SpaLink href={buildWatchHref(item.card.id, playlistId)}>`.
   - `GlobalSearchModal`: result items render `<SpaLink href={buildItemHref(item.id)}>` so `Ctrl/Cmd+Click` or middle-click on any search result opens `/items/:id` in a new tab, while `Enter` keyboard navigation and plain left-click open `ItemDetailsModal` (`/items/:id`) and close the search modal.
4. **`App.tsx`:**
   - Derive active view from `route = useAppRoute()`, maintaining `backgroundRoute` (updated whenever `route.kind` is not `'item'` and not `'watch'`).
   - Ensure `BrowseScreen` passes `onSelectItem={(id) => navigateToRoute({ kind: 'item', itemId: id })}` (or `App` centralizes `selectedItemId = route.kind === 'item' ? route.itemId : null` so clicking **any** card on Browse, FolderBrowser, Favorites, Playlists, or GlobalSearch navigates to `/items/:id` and renders a single unified `ItemDetailsModal`!).
     - *Check existing tests carefully:* `BrowseScreen.test.tsx`, `FavoritesScreen.test.tsx`, `FolderBrowser.test.tsx`, and `Playlists.test.tsx` test `BrowseScreen` / `FavoritesScreen` / `FolderBrowser` / `PlaylistDetailView` in isolation and expect clicking a card to open `ItemDetailsModal` even when rendered without `App.tsx`!
     - **Clean pattern that satisfies BOTH standalone component tests AND `App.tsx` `/items/:id` URL sync:**
       - Keep each screen's `ItemDetailsModal` working when `selectedItemId` is set locally, **OR** pass an optional `onInspectItem?: (itemId: number) => void` prop from `App.tsx` to `BrowseScreen`, `FavoritesScreen`, and `PlaylistsScreen`! When `onInspectItem` is provided (in `App.tsx`), clicking a card calls `onInspectItem(id)` $\to$ `navigateToRoute({ kind: 'item', itemId: id })` and `App.tsx` renders the routed `ItemDetailsModal`; when `onInspectItem` is omitted (in isolated unit tests of `BrowseScreen`, `FavoritesScreen`, `FolderBrowser`, `PlaylistDetailView`), the component falls back to its internal `setSelectedItemId(id)` state! That guarantees 100% backwards compatibility with every existing component test while giving `App.tsx` one single clean `/items/:id` modal and history entry.
   - Reset `window.history.replaceState(null, '', '/')` in `App.test.tsx` `beforeEach` (or ensure tests starting at `/` stay isolated if a previous test navigated to `/favorites` or `/watch/42`).
5. **`README.md` & `docs/CLIENT_GUIDE.md`:**
   - Update `README.md` Key Features (`Integrated Cinema Web App & Studio`) to mention clean HTML5 deep-link URLs (`/items/:id`, `/watch/:id`, `/libraries/:id`, `/favorites`, `/playlists/:id` with native new-tab opening) and numbered pagination (`<PaginationBar />` with `?page=N`).
   - Update `docs/CLIENT_GUIDE.md` widget data section (`total_count` now populated on all list/shelf widget macros) and `403 LIBRARY_LOCKED` error matrix (`library_id` field included on `LIBRARY_LOCKED`, never on `LIBRARY_FORBIDDEN`).

- [ ] **Step 4: Run full frontend & backend verification**

Run:
```bash
npm --prefix web test -- --run --maxWorkers=2
npm --prefix web run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```
Expected: All Vitest test suites PASS, production Vite bundle builds cleanly, and Rust checks pass with 0 warnings.

- [ ] **Step 5: Commit Task 4**

```bash
git add web/ README.md docs/CLIENT_GUIDE.md
git commit -m "feat(web,docs): wire deep-link /items and /watch URLs, new-tab unlock recovery, and ?page routing"
```
