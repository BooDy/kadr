# Numbered Web Pagination & Deep-Link Video/Item URLs (`v0.8.0`)

- **Date:** 2026-12-13
- **Milestone:** `v0.8.0` — Web Navigation & Paging Upgrade (ahead of `v1.0.0` Final Benchmark & Protocol Freeze)
- **Status:** Draft for User Spec Review

---

## 1. Goal & Scope

Deliver two everyday Web UX upgrades across Kadr's React SPA and Axum server without adding any external Rust or npm dependencies:

1. **Numbered Page Navigation Replacing `"Load More"` Everywhere:**
   - Replace cumulative `"Load More"` buttons across `GridWidget`, `DenseListWidget`, and `FavoritesScreen` (and paginate large `FolderBrowser` directories > 48 entries) with a unified, accessible `<PaginationBar />` (`‹ Prev`, `1 … 4 [5] 6 … 42`, `Next ›`, plus `"Showing X–Y of Z"`).
   - Switch from infinite DOM accumulation to **single-page slice replacement** (`offset = (page - 1) * pageSize`), keeping DOM size bounded and fast on 50,000-item libraries.
   - Populate exact `total_count: Some(total)` on **every** paginated `WidgetResolver` macro (`RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` in addition to `LibraryItems`, `CustomQuery`, `Favorites`, and `PlaylistItems`) so numbered pagination always displays exact total pages.
   - Sync active page numbers with `?page=N` URL query parameters on dedicated screens (`Favorites`, Library catalog screens, and Folder Browser).
2. **Unique Deep-Link URLs for Every Media Item (`/items/:id`), Video Playback (`/watch/:id`) & Top-Level Screens:**
   - Render real HTML5 `<a href="...">` anchors (`<SpaLink />`) on every media card, title, Spotlight CTA, episode row, playlist track, search result, and top-bar tab so **middle-click**, **`Ctrl/Cmd+Click`**, **`Shift+Click`**, and **right-click $\to$ "Open link in new tab" / "Copy link address"** work natively in all browsers:
     - Clicking/opening a card, row title, search hit, or *More Info* opens **`/items/:itemId`** (Item Details).
     - Clicking/opening any **Play** button or episode thumbnail opens **`/watch/:itemId`** (launching `CinemaPlayer` directly in the current or new tab, with optional `?playlist=:playlistId` queue hydration).
   - Full HTML5 History (`pushState` / `replaceState` / `popstate`) synchronization across `/`, `/libraries/:libraryId`, `/favorites`, `/playlists`, `/playlists/:playlistId`, `/studio`, `/admin`, `/items/:itemId`, and `/watch/:itemId`.
   - Seamless new-tab auth & private-library PIN recovery: opening `/items/42` or `/watch/42` in a fresh tab preserves the target URL across profile login and automatically prompts the 4-digit Library PIN `PinKeypad` if the item resides in a locked private library (`403 LIBRARY_LOCKED` returning `library_id`).

### Explicit Non-Goals
- Zero new npm packages (`react-router` is **not** added) and zero new Rust crates or SQLite schema migrations.
- Horizontal `CarouselWidget` shelves on multi-shelf screens remain horizontal scroll rails (their cards link to `/items/:id`, while paginated `GridWidget` and `DenseListWidget` shelves get `<PaginationBar />`).

---

## 2. Architecture & Component Design

### 2.1 Backend Enhancements (`kadr-storage` & `kadr-server`)

#### A. Exact `total_count` Across All Paginated `QueryMacro` Variants
In `crates/kadr-storage/src/repos/widget_queries.rs` & `media_item_repo.rs`:
- Add `(Vec<MediaItem>, u64)` count-paired variants (running `SELECT COUNT(*)` with the identical `JOIN libraries l`, optional `LEFT JOIN user_playback_states ups`, RBAC `LibraryAccessEnvelope`, and `WidgetFilterConfig` `WHERE` predicates in the same `conn.interact` closure):
  - `find_recently_added_paginated_with_count_for_user_with_access(...) -> Result<(Vec<MediaItem>, u64)>`
  - `find_top_rated_paginated_with_count_for_user_with_access(...) -> Result<(Vec<MediaItem>, u64)>`
  - `find_by_genre_paginated_with_count_for_user_with_access(...) -> Result<(Vec<MediaItem>, u64)>`
- In `crates/kadr-server/src/resolver/resolver.rs` (`resolve_binding_for_user_with_access`):
  - Update `QueryMacro::RecentlyAdded`, `QueryMacro::TopRated`, and `QueryMacro::GenreShelf` to use the count-paired queries, setting `has_more = (offset as u64 + cards.len() as u64) < total` and returning `Ok((cards, next_cursor, Some(total)))`.
  - Update `QueryMacro::ContinueWatching`: evaluate `accessible_states` against `binding.filters` (when `binding.filters.is_some()`, batch-load items for `accessible_states` so filter predicates apply consistently before counting and slicing; when `binding.filters.is_none()`, `total = accessible_states.len() as u64` after verifying non-deleted item existence or slicing cleanly), returning `Ok((cards, next_cursor, Some(total)))`.

#### B. `library_id` in `403 LIBRARY_LOCKED` Responses (Zero-Leak RBAC Precedence Preserved)
In `crates/kadr-server/src/api/access_guard.rs`:
- Keep `LibraryDenial::Forbidden` (`403 LIBRARY_FORBIDDEN`) **always evaluated first** and **never** including `library_id` or any metadata (preserving strict zero-leak RBAC isolation for users without permission to a library).
- Extend `LibraryDenial::Locked` (or `LibraryDenial::into_api_error_for_library(self, library_id: Option<&str>)`) so when an authorized user hits a PIN-locked private library on `verify_library_id_access` / `verify_optional_user_asset_library_access` (used by `/api/v1/items/{id}/details`, `/api/v1/stream/{id}`, `/api/v1/media/{id}/hls/*`, `/api/v1/libraries/{id}/folders`, etc.), the `403` JSON payload includes `"library_id"`:
  ```json
  {
    "error": "LIBRARY_LOCKED",
    "code": "LIBRARY_LOCKED",
    "library_id": "private-vault"
  }
  ```
- This allows a brand-new browser tab opened directly at `/items/42` or `/watch/42` (which has the user's `localStorage` JWT but empty per-tab `sessionStorage` unlock tokens) to look up the matching `Library` from `GET /api/v1/libraries`, prompt `"Unlock <Library Name>"` via `PinKeypad`, store the unlock token, and immediately load the requested item or video stream.

#### C. Unmatched `/api/*` `404` Guard Under `mount_web_serving`
In `crates/kadr-server/src/api/mod.rs`:
- Ensure any unmatched `/api` or `/api/{*path}` request returns HTTP `404 Not Found` JSON (`{"error": "Not found"}`) **before** the static SPA `ServeDir` fallback (`index.html`), while every non-API client route (`/`, `/items/42`, `/watch/42`, `/libraries/movies`, `/favorites`, `/playlists/pl-1`, `/studio`, `/admin`) falls back to `200 OK` `index.html`.

---

### 2.2 Frontend URL Router & `<SpaLink />` (`web/src/router/`)

#### A. Route Model & Pure Codec (`web/src/router/routes.ts`)
```ts
export type AppRoute =
  | { kind: 'home' }
  | {
      kind: 'library';
      libraryId: string;
      page: number; // >= 1
      viewMode: 'catalog' | 'folders';
      folderPath: string;
    }
  | {
      kind: 'favorites';
      page: number; // >= 1
      itemType: FavoritesFilterType;
      sort: FavoritesSort;
    }
  | { kind: 'playlists'; playlistId: string | null }
  | { kind: 'studio' }
  | { kind: 'admin' }
  | { kind: 'item'; itemId: number }
  | { kind: 'watch'; itemId: number; playlistId: string | null };
```

**Canonical Path Formatting (`formatAppRoute` & helper builders `buildItemHref(id)`, `buildWatchHref(id, playlistId?)`, `buildLibraryHref(...)`, `buildFavoritesHref(...)`, `buildPlaylistHref(id?)`):**
- `home` $\to$ `/`
- `library` $\to$ `/libraries/<encodeURIComponent(libraryId)>`
  - Appends `?view=folders` (and `&folder=<encoded>` if non-empty) when `viewMode === 'folders'`.
  - Appends `?page=<page>` (or `&page=<page>`) only when `page > 1` (keeping Page 1 URLs clean).
- `favorites` $\to$ `/favorites` (appending `type`, `sort` when non-default, and `page` when `page > 1`).
- `playlists` $\to$ `/playlists` or `/playlists/<encodeURIComponent(playlistId)>`.
- `studio` $\to$ `/studio`; `admin` $\to$ `/admin`.
- `item` $\to$ `/items/<itemId>`.
- `watch` $\to$ `/watch/<itemId>` (with `?playlist=<encoded>` when `playlistId` is present).

**Route Parsing (`parseAppRoute(pathname: string, search: string): AppRoute`):**
- Normalizes trailing slashes, parses positive integer `:itemId` (`Number.isSafeInteger(n) && n > 0`; invalid IDs fall back safely to `{ kind: 'home' }`), clamps `page` (`Math.max(1, parseInt(..., 10) || 1)`), validates `FavoritesFilterType` / `FavoritesSort`, and falls back unknown paths to `{ kind: 'home' }`.

#### B. History Store & `<SpaLink />` (`web/src/router/history.ts` & `SpaLink.tsx`)
- Lightweight singleton history listener using `useSyncExternalStore` over `window.location.pathname + window.location.search`:
  - `navigateToHref(href: string, options?: { replace?: boolean })`: calls `window.history.pushState` (or `replaceState`) when target differs from current `pathname + search`, then notifies subscribers synchronously.
  - Subscribes to `window.addEventListener('popstate', ...)` so Browser Back / Forward buttons update `App` state immediately.
- `<SpaLink href={...} replace={...} onClick={...} ...>`:
  - Renders a genuine `<a href={href}>`.
  - On click:
    1. Runs optional `onClick(e)`. If `e.defaultPrevented`, returns.
    2. Checks `isPlainLeftClick(e)`: `e.button === 0 && !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && (!target || target === '_self') && !download`.
    3. If `isPlainLeftClick(e)` is **false** (middle-click, `Ctrl+Click`, `Cmd+Click`, `Shift+Click`), does **not** call `preventDefault()` — browser opens the new tab/window natively!
    4. If **true**, calls `e.preventDefault()` and `navigateToHref(href, { replace })`.

#### C. Accessible Stretched-Link Card Pattern (No Nested `<button>` Inside `<a>`)
HTML5 forbids `<button>` descendants inside `<a>` (and nested interactive controls cause unpredictable middle-click/screen-reader behavior). Across `GridWidget`, `CarouselWidget`, `FavoritesScreen`, and `FolderBrowser`:
- Card outer container is `<div className="group relative ...">` (no `role="button"` wrapper wrapping inner buttons).
- Primary card link is `<SpaLink href={buildItemHref(item.id)} aria-label={item.title} className="... after:absolute after:inset-0 after:z-10 ...">` covering the card surface.
- Secondary overlay controls sits above the stretched link via `relative z-20`:
  - `FavoriteButton` (`<button>`) and `WatchStateButton` (`<button>`).
  - Direct Play action button where present (`FolderBrowser`, `DenseListWidget`, `EpisodeCard`, `PlaylistDetailView`, `SpotlightWidget`, `ItemDetailsModal` Play CTA): `<SpaLink href={buildWatchHref(item.id)} className="relative z-20 ...">` (when `item.media_type !== 'show' && item.media_type !== 'season'`).
- Result: Right-clicking or middle-clicking anywhere on a poster card opens `/items/:id` in a new tab, while right-clicking or middle-clicking any **Play** button opens `/watch/:id` directly in a new tab!

#### D. Deep-Link Lifecycle in `App.tsx`
1. **Background Browse Context + `/items/:itemId` Overlay:**
   - `App` tracks `route: AppRoute` (from `useAppLocation()`) alongside `backgroundRoute` (the last non-`item`, non-`watch` browse route visited in this tab, defaulting to `{ kind: 'home' }`).
   - When the user clicks a card in-app (`/` $\to$ `/items/42`), `backgroundRoute` remains `{ kind: 'home' }` (or `{ kind: 'library', libraryId: 'movies', page: 3, ... }`), so the underlying grid stays mounted at its exact scroll position behind `ItemDetailsModal`! Closing the modal navigates back (via `history.back()` if an in-app push opened it, or `navigateToRoute(fallbackRoute)` when opened directly in a new tab).
   - When `/items/42` is opened directly in a **fresh tab** (`hasInTabHistory === false`), `App` renders `ItemDetailsModal` over a clean background (and once `details.library_id` resolves, closing the modal navigates cleanly to `/libraries/<details.library_id>` or `/`).
2. **Direct `/watch/:itemId` Playback & Queue Hydration:**
   - Navigating to `/watch/42` mounts `<CinemaPlayer itemId={42} ... />`.
   - If `?playlist=<playlistId>` is present and `playerQueue` isn't already loaded in memory (e.g. opened `/watch/42?playlist=pl-1` in a new tab), `App` fetches `api.getPlaylist(playlistId)` in the background and hydrates `playerQueue` + `playerQueueIndex` matching `itemId === 42` so Next/Prev queue controls work even in a freshly opened tab!
   - When `CinemaPlayer` advances tracks inside a queue (`onSelectQueueIndex`), `App` calls `navigateToHref(buildWatchHref(nextId, activeQueuePlaylistId), { replace: true })` so the URL bar stays up to date without flooding Browser Back history.
3. **Unauthenticated & Private-Library PIN Unlock Recovery on Deep Links:**
   - When `!currentUser`, `ProfileSelect` renders **without** overwriting `window.location`; upon `handleAuthSuccess`, if the initial URL was a deep link (`/items/42`, `/watch/42`, `/libraries/movies?page=2`, `/favorites`, etc.), `App` stays on that route instead of forcing `/`. (Explicitly clicking *Switch Profile* or *Logout* while already signed in resets to `/` so one profile's private URL isn't left open for another household member.)
   - If `ItemDetailsModal` or `CinemaPlayer` encounters `ApiError` with `status === 403 && code === 'LIBRARY_LOCKED'` (carrying `details.library_id`), it notifies `App` (`onLibraryLocked(libraryId)`), which opens the 4-digit `PinKeypad` modal for that library and automatically retries/remounts `/items/:id` or `/watch/:id` upon unlock!

---

### 2.3 Numbered `<PaginationBar />` & Paginated Views (`web/src/components/common/PaginationBar.tsx`)

#### A. Page Window Algorithm (`buildPaginationTokens(currentPage, totalPages)`)
Pure, unit-tested helper returning `Array<number | 'ellipsis'>` (1-based):
- If `totalPages <= 7`: returns `[1, 2, ..., totalPages]`.
- If `currentPage <= 4`: returns `[1, 2, 3, 4, 5, 'ellipsis', totalPages]`.
- If `currentPage >= totalPages - 3`: returns `[1, 'ellipsis', totalPages - 4, totalPages - 3, totalPages - 2, totalPages - 1, totalPages]`.
- Otherwise: returns `[1, 'ellipsis', currentPage - 1, currentPage, currentPage + 1, 'ellipsis', totalPages]`.

#### B. `<PaginationBar />` Props & Rendering
```ts
export interface PaginationBarProps {
  currentPage: number; // 1-based
  totalItems: number;
  pageSize: number;
  loading?: boolean;
  onPageChange: (page: number) => void;
  getPageHref?: (page: number) => string;
  itemLabel?: string; // default "items"
}
```
- Hidden when `Math.ceil(totalItems / pageSize) <= 1`.
- Displays range caption (`Showing 25–48 of 312 items`) + `<nav aria-label="Pagination">` containing:
  - **Previous** control (`aria-label="Previous page"`, disabled on page `1` or while `loading`).
  - Numbered page controls (`1 … 4 [5] 6 … 13`), with `aria-current="page"` and `bg-cta text-white` styling on `currentPage`.
  - **Next** control (`aria-label="Next page"`, disabled on `totalPages` or while `loading`).
  - When `getPageHref` is provided and a control is enabled, renders `<SpaLink href={getPageHref(targetPage)}>` (also calling `onPageChange(targetPage)` on plain left-click); otherwise renders `<button type="button" onClick={() => onPageChange(targetPage)}>`.

#### C. View Integrations
1. **`api.getWidgetDataPage` (`web/src/api/client.ts`):**
   - Add `getWidgetDataPage(widgetId, page, limit, sort?, screenId?, targetDevice?): Promise<WidgetDataResponse>` returning `{ widget_id, items, next_cursor, total_count }`.
   - Keep `getWidgetData(...)` delegating to `getWidgetDataPage(...).then(r => r.items || [])` so existing callers remain untouched.
2. **`GridWidget` (`web/src/components/browse/GridWidget.tsx`):**
   - Accepts optional `page?: number`, `onPageChange?: (page: number) => void`, `getPageHref?: (page: number) => string`, and `pageSize?: number` (resolved from the widget's `binding.limit` when passed by `BrowseScreen`, defaulting to `24`).
   - Page `1` uses `initialItems` when hydrated by `GET /api/v1/screens/:id` (unless `page > 1` on initial mount, in which case it immediately fetches `getWidgetDataPage(widgetId, page - 1, effectivePageSize, ...)`).
   - Changing to page `P` replaces `items` with page `P`'s items, updates `resolvedTotalCount` (`res.total_count ?? totalCount`), clamps if `P > totalPages`, and scrolls the widget `<section>` into view smoothly if its top is above the viewport.
   - Removes `"Load More"` completely and renders `<PaginationBar />`.
3. **`DenseListWidget` (`web/src/components/browse/DenseListWidget.tsx`):**
   - Same exact 1-based page-slice model (`effectivePageSize = pageSize ?? (binding.limit || 20)`), replacing `"Load More"` with `<PaginationBar />`.
4. **`BrowseScreen` (`web/src/components/browse/BrowseScreen.tsx`):**
   - Accepts `page?: number`, `onPageChange?: (page: number) => void`, and `getPageHref?: (page: number) => string`.
   - On library catalog screens (`screenId !== 'home'`), wires the primary paginated catalog widget (`GridWidget` or `DenseListWidget`) directly to the URL's `?page=N` (`page`, `onPageChange`, `getPageHref`), while multi-widget screens (`home` or custom screens with multiple grids) manage independent per-widget page state cleanly.
5. **`FavoritesScreen` (`web/src/components/favorites/FavoritesScreen.tsx`):**
   - `PAGE_SIZE = 24` (divisible by 2, 3, 4, and 6 grid columns).
   - Controlled or URL-synced `page` (`1`-based), `itemType`, and `sort`: fetches `api.getFavorites({ item_type, sort, limit: 24, offset: (page - 1) * 24 })`, replaces `data.items` with the single page slice, clamps `page` to `Math.max(1, Math.ceil(total_count / 24))` if out-of-range (e.g. after unfavoriting the last item on the final page), and renders `<PaginationBar getPageHref={...} />` in place of `"Load More"`.
6. **`FolderBrowser` (`web/src/components/browse/FolderBrowser.tsx`):**
   - Slices `data.items` (media items) by `FOLDER_PAGE_SIZE = 48` using 1-based `page` (synced with `/libraries/:id?view=folders&folder=...&page=N`), rendering `<PaginationBar />` whenever `data.items.length > 48`, and resetting to `page = 1` when navigating to another folder.

---

## 3. Error Handling & Edge Cases

- **Invalid or Deleted Item Deep Links (`/items/999999` or `/watch/999999`):** `ItemDetailsModal` and `CinemaPlayer` already display clean error states with a close/back action; closing navigates to `/` (or `backgroundRoute`).
- **Stale Page Numbers (`?page=99` on a 2-page catalog):** Whenever `totalCount > 0` and `currentPage > totalPages`, the view automatically clamps to `totalPages` via `replace: true` so the user lands on the last valid page without a dead history entry.
- **Unfavoriting Items on `FavoritesScreen`:** Removing an item decrements `totalCount` and removes the card; if the current page slice becomes empty and `page > 1`, `FavoritesScreen` steps back to `page - 1` (or refetches the current page when more pages follow so a full 24-card page stays populated).
- **Keyboard & Screen Reader Accessibility:** Stretched-link cards remain single-stop `Tab` targets (`<SpaLink>` for card details, followed by ♥ Favorite, ✓ Watched, and ▶ Play `<SpaLink>` where present), and `<PaginationBar>` uses `<nav aria-label="Pagination">` + `aria-current="page"`.

---

## 4. Verification Strategy

1. **Rust Tests (`kadr-storage` & `kadr-server`):**
   - Unit/integration tests in `widget_queries_test.rs` & `widget_resolver_test.rs` asserting exact `Some(total_count)` across `RecentlyAdded`, `TopRated`, `GenreShelf`, and `ContinueWatching` with pagination, RBAC `selected` library allowlists, private-library lock filtering, and `WidgetFilterConfig` predicates.
   - API tests verifying `403 LIBRARY_LOCKED` includes `"library_id"` while `403 LIBRARY_FORBIDDEN` never includes `"library_id"`.
   - `e2e_web_serving_test.rs` verifying `GET /items/42`, `GET /watch/42`, `GET /libraries/movies`, `GET /favorites` return `200 OK` `index.html`, while `GET /api/v1/does-not-exist` returns `404 Not Found` JSON.
2. **Frontend Tests (`Vitest`):**
   - `web/src/router/routes.test.ts` & `SpaLink.test.tsx`: round-trip route parsing/formatting, plain left-click SPA navigation vs. `ctrlKey`/`metaKey`/`shiftKey`/middle-button (`button === 1`) native browser pass-through.
   - `web/src/components/common/PaginationBar.test.tsx`: token windowing (`<= 7` pages, start/middle/end ellipses), `aria-current="page"`, disabled Prev/Next bounds, and `<SpaLink>` `href` rendering.
   - Updated & expanded `GridWidget.test.tsx`, `DenseListWidget.test.tsx`, `FavoritesScreen.test.tsx`, `FolderBrowser.test.tsx`, `ItemDetailsModal.test.tsx`, and `App.test.tsx` (verifying zero `"Load More"` buttons remain, numbered page switching, `<a href="/items/:id">` and `<a href="/watch/:id">` attributes across surfaces, direct new-tab boot on `/items/:id` and `/watch/:id`, post-auth deep-link preservation, and private-library PIN unlock recovery).
