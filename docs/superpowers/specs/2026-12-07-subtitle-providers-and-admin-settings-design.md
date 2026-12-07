# Persisted OpenSubtitles + SubDL Providers & Admin Subtitle Settings Design (`v0.6` Part 2)

**Date:** 2026-12-07  
**Status:** Approved

---

## 1. Overview & Goals

Deliver **Part 2 of 2** of the **`v0.6` Subtitle Engine Completion** milestone on the path to `v1.0.0`:

1. **Part 1 (Completed):** Pure-Rust Legacy Charset Auto-Normalization (`UTF-8`, `UTF-16LE` / `UTF-16BE`, `Windows-1256` Arabic, and `Windows-1252` / `ISO-8859-1` Western Latin $\to$ `UTF-8`) across `.srt`, `.vtt`, `.ass` / `.ssa`, and `.nfo` sidecars/downloads with `.charset_v2` WebVTT cache self-healing, plus In-Player Live Subtitle Sync Offset (`±5.0s` in `50ms` steps).
2. **Part 2 (this spec):** Admin-Persisted Subtitle Provider Settings (`OpenSubtitles.com` + `SubDL.com` API keys, preferred languages, and hearing-impaired preference in SQLite `settings`), unified release-aware multi-provider search & download with zero-dependency `.zip` extraction, and a dedicated Admin `Subtitles` configuration tab plus upgraded player/modal search UX.

*(AI/LLM subtitle translation remains deferred to out-of-process plugins / post-`1.0`.)*

### 1.1 Primary Goals

- **Live Admin-Persisted Provider Configuration:** Persist `OpenSubtitles.com` and `SubDL.com` credentials, enable flags, preferred subtitle languages, and SDH/hearing-impaired preference in SQLite `settings` (`SettingsRepository`) with masked API key hints (`••••abcd`) and instant hot-reload without restarting Kadr.
- **Dual-Provider Concurrent Search & Partial-Failure Resilience:** Fan out on-demand subtitle searches concurrently across all enabled + configured providers (`OpenSubtitles` and `SubDL`) using rich item context (`imdb_id`, `tmdb_id`, `series_title`, `season`, `episode`, `release_year`, `file_name`), returning surviving matches + `warnings` if one upstream fails or hits rate limits.
- **Release-Aware Result Ranking:** Deterministically rank merged matches by filename stem / release-group / resolution / video-codec / `SxxExx` similarity, hearing-impaired preference, preferred-language order, and popularity (`download_count`, `rating`).
- **SSRF-Safe Download Routing & Zero-Dependency `.zip` Unpacking:** Route downloads via self-describing provider-prefixed `file_id` tokens (`os:<numeric_id>` and `sd:<validated_sub_path>`, preserving legacy unprefixed numeric IDs for backward compatibility), extract SubDL `.zip` archives in pure Rust via existing `flate2::read::DeflateDecoder` under strict `16 MiB` bomb guards, normalize legacy encodings to `UTF-8`, and persist with accurate `SubtitleFormat` (`.srt`, `.ass`, `.vtt`).
- **Clean Admin & Viewer UX:** Add a dedicated `Subtitles` tab (`SubtitleSettingsPanel.tsx`) to `AdminDashboard`, update `PlayerControls` and `ItemDetailsModal` with provider/SDH badges, server-backed default preferred languages, actionable unconfigured guidance, and downloaded-track deletion in `ItemDetailsModal`.

### 1.2 Architectural Invariants Preserved

- **Zero New Cargo or npm Dependencies:** Reuses `reqwest` (`rustls-tls`) for HTTPS provider calls and `flate2` (already in `kadr-server`) for pure-Rust ZIP `Deflate` decompression; `Cargo.lock` and `web/package-lock.json` gain zero new packages.
- **Zero Database Schema Migrations:** All subtitle provider settings live in the existing `settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)` SQLite table.
- **On-Demand Only (Quota Safe):** Online searches and downloads run strictly on explicit user request from `CinemaPlayer` or `ItemDetailsModal`, preserving fast library scans and protecting daily provider download quotas.
- **Bounded Memory & Zero SSRF Surface:** Upstream downloads and uncompressed ZIP payloads are capped at `16 MiB` (`16 * 1024 * 1024` bytes), and `sd:` download tokens only accept validated `/subtitle/...` relative paths joined onto SubDL's configured download origin.

---

## 2. Backend Architecture (`kadr-core` & `kadr-server`)

### 2.1 Core Subtitle Domain Extensions (`crates/kadr-core/src/subtitles.rs`)

Add `SubtitleProvider` and extend `OnlineSubtitleMatch` backward-compatibly:

```rust
/// Online subtitle provider identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleProvider {
    #[default]
    Opensubtitles,
    Subdl,
}

impl SubtitleProvider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Opensubtitles => "opensubtitles",
            Self::Subdl => "subdl",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Opensubtitles => "OpenSubtitles",
            Self::Subdl => "SubDL",
        }
    }
}

/// Match candidate returned from online subtitle provider search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnlineSubtitleMatch {
    /// Self-routing download identifier (`"os:<file_id>"` or `"sd:<sub_path>"`).
    pub id: String,
    #[serde(default)]
    pub provider: SubtitleProvider,
    pub language: String,             // Normalized code, e.g. "en", "ar", "pt-br"
    pub release_name: Option<String>, // Release name / filename sync hint
    pub hearing_impaired: bool,
    pub format: String,               // "srt", "ass", "vtt"
    pub download_count: u32,
    pub rating: Option<f32>,
}
```

### 2.2 Persisted Subtitle Settings (`crates/kadr-server/src/subtitles/settings.rs`)

Store subtitle provider configuration in `SettingsRepository` (mirroring `crates/kadr-server/src/metadata/settings.rs`):

| Setting Key | Stored Format | Default / Fallback |
|---|---|---|
| `subtitles.preferred_languages` | Comma-separated normalized codes (`"en,ar"`) | `"en"` |
| `subtitles.hearing_impaired` | `"include"` \| `"prefer"` \| `"exclude"` | `"include"` |
| `subtitles.opensubtitles.enabled` | `"true"` \| `"false"` | `true` if effective API key is non-empty, else `false` |
| `subtitles.opensubtitles.api_key` | Trimmed secret string | Falls back to `KADR_OPENSUBTITLES_API_KEY` env var when unset in SQLite |
| `subtitles.subdl.enabled` | `"true"` \| `"false"` | `true` if effective API key is non-empty, else `false` |
| `subtitles.subdl.api_key` | Trimmed secret string | Falls back to `KADR_SUBDL_API_KEY` env var when unset in SQLite |

#### Key Rules & Validation

1. **Env Fallback vs. Explicit Clear:**
   - If `subtitles.<provider>.api_key` has **no row** in SQLite, `load_subtitle_settings` checks `KADR_OPENSUBTITLES_API_KEY` / `KADR_SUBDL_API_KEY` (and if an explicit `OpenSubtitlesClient` startup key was injected in tests, uses that fallback).
   - If an admin explicitly saves `""` via `PUT /api/v1/admin/settings/subtitles`, the row `""` is stored in SQLite, overriding any env fallback so "Clear Key" always disables the key deterministically.
2. **Language Code Normalization (`normalize_language_code` & `parse_language_list`):**
   - Maps common ISO 639-2 / English names and region tags into canonical lowercase codes:
     - `"eng"` / `"english"` / `"en-us"` / `"en-gb"` $\to$ `"en"`
     - `"ara"` / `"arabic"` / `"ar-eg"` / `"ar-sa"` $\to$ `"ar"`
     - `"fre"` / `"fra"` / `"french"` / `"fr-fr"` $\to$ `"fr"`
     - `"spa"` / `"spanish"` / `"es-es"` / `"es-la"` $\to$ `"es"`
     - `"ger"` / `"deu"` / `"german"` / `"de-de"` $\to$ `"de"`
     - `"jpn"` / `"japanese"` / `"ja-jp"` $\to$ `"ja"`
     - `"ita"` / `"italian"` $\to$ `"it"`, `"rus"` / `"russian"` $\to$ `"ru"`, `"tur"` / `"turkish"` $\to$ `"tr"`, `"kor"` / `"korean"` $\to$ `"ko"`, `"hin"` / `"hindi"` $\to$ `"hi"`, `"dut"` / `"nld"` / `"dutch"` $\to$ `"nl"`, `"pol"` / `"polish"` $\to$ `"pl"`
     - Preserves `"pt-br"` (`"pob"` / `"brazilian"` / `"pt_br"` $\to$ `"pt-br"`, `"por"` / `"portuguese"` $\to$ `"pt"`) and `"zh-cn"` / `"zh-tw"` / `"zh"` (`"chi"` / `"zho"` / `"chinese"` $\to$ `"zh"`).
   - Rejects tokens containing control characters or non-`[a-z0-9-]` characters (after normalization) or $>16$ chars; deduplicates while preserving user priority order; defaults an empty list to `vec!["en".to_string()]` (max `12` preferred languages).
3. **Secret Masking:**
   - Raw API keys are **never** serialized in HTTP responses or `tracing` logs.
   - `mask_api_key` returns `"••••<last4>"` when key length $\ge 8$, or `"••••"` for shorter non-empty keys.
4. **Admin HTTP Payloads (`GET` / `PUT /api/v1/admin/settings/subtitles`):**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
   #[serde(rename_all = "snake_case")]
   pub enum HearingImpairedPreference {
       #[default]
       Include,
       Prefer,
       Exclude,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   pub struct ProviderSettingsStatus {
       pub enabled: bool,
       pub api_key_configured: bool,
       pub api_key_hint: Option<String>,
   }

   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   pub struct SubtitleSettingsResponse {
       pub preferred_languages: Vec<String>,
       pub hearing_impaired: HearingImpairedPreference,
       pub opensubtitles: ProviderSettingsStatus,
       pub subdl: ProviderSettingsStatus,
   }

   #[derive(Debug, Clone, Default, Deserialize)]
   pub struct SubtitleSettingsUpdate {
       pub preferred_languages: Option<Vec<String>>,
       pub hearing_impaired: Option<HearingImpairedPreference>,
       pub opensubtitles_enabled: Option<bool>,
       pub opensubtitles_api_key: Option<String>,
       pub subdl_enabled: Option<bool>,
       pub subdl_api_key: Option<String>,
   }
   ```
   - Both `GET` and `PUT /api/v1/admin/settings/subtitles` require `RequireAdmin` (`401` unauthenticated, `403` non-admin). Invalid characters (`\r`, `\n`, `\0`) in API keys or invalid language codes return `400` with `{ "error": "INVALID_SETTINGS", "message": "..." }`.

### 2.3 Provider Clients & Context-Rich Queries

#### `SubtitleSearchContext`
Built by `OnlineSubtitleService` from the target `MediaItem` (and, when `item.item_type == MediaType::Episode` and `imdb_id`/`tmdb_id` are missing on the episode row, also checking the parent `Show` via `media_repo.find_show_by_title(&item.library_id, series_title)`):

```rust
#[derive(Debug, Clone, Default)]
pub struct SubtitleSearchContext {
    pub query_title: String,          // series_title for Episode, else item.title
    pub episode_title: Option<String>,
    pub year: Option<u32>,
    pub is_episode: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub imdb_id: Option<String>,      // item-level for Movie, or episode/parent-show metadata
    pub parent_imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub parent_tmdb_id: Option<i64>,
    pub file_name: String,
    pub release_group: Option<String>,
    pub resolution_height: Option<u32>,
    pub video_codec: Option<String>,
}
```

#### `OpenSubtitlesClient` (`crates/kadr-server/src/subtitles/opensubtitles.rs`)
- Update `USER_AGENT` to `concat!("Kadr Media Server v", env!("CARGO_PKG_VERSION"))`.
- Add `search_with_context(&self, api_key_override: Option<&str>, ctx: &SubtitleSearchContext, languages: &[String])` and `download_with_key(&self, api_key_override: Option<&str>, file_id: &str)` while keeping existing `new(api_key, base_url)`, `is_configured()`, `search(...)`, and `download(...)` methods working so all existing unit and integration tests compile untouched.
- Query parameter construction:
  - Always pass `languages` mapped to OpenSubtitles lowercase codes (`en`, `ar`, `pt-br`, `zh-cn`, etc., joined by `,`).
  - For episodes (`ctx.is_episode == true`): pass `type=episode`, `season_number`, `episode_number`, and prefer `parent_tmdb_id` or `parent_imdb_id` (formatted as digits without leading `tt` or full `tt...` per OpenSubtitles v1 integer/string rules: OpenSubtitles REST v1 expects numeric ID without `tt` for `imdb_id`/`parent_imdb_id`, e.g. `1375666`), always also falling back/including `query = ctx.query_title` when no external ID is present.
  - For movies: pass `type=movie`, prefer `imdb_id` (numeric digits stripped of `tt`) or `tmdb_id`, otherwise `query = ctx.query_title` + `year`.
- Emits matches with `provider: SubtitleProvider::Opensubtitles` and `id: format!("os:{raw_file_id}")`.
- Download accepts both `"os:<digits>"` and legacy bare `"<digits>"`, enforcing `MAX_SUBTITLE_TEXT_BYTES` (`16 MiB`) on the downloaded body.

#### `SubDLClient` (`crates/kadr-server/src/subtitles/subdl.rs`)
- Endpoints:
  - Default API base: `https://api.subdl.com/api/v1`
  - Default download base: `https://dl.subdl.com`
  - Configurable in constructor (`SubDLClient::new(api_key, api_base_url, download_base_url)`) for deterministic local Axum mock testing.
- **Search (`GET {api_base_url}/subtitles`):**
  - Query params:
    - `api_key`: effective SubDL API key (never logged in `tracing` events; URL logged without `api_key`).
    - `subs_per_page = "30"`, `unpack = "1"`.
    - `type`: `"tv"` if `ctx.is_episode` else `"movie"`.
    - `languages`: comma-separated SubDL uppercase language codes (`EN`, `AR`, `FR`, `ES`, `DE`, `JA`, `IT`, `RU`, `TR`, `KO`, `HI_IN`/`HI`, `BR_PT` for `pt-br`, `PT`, `ZH` for `zh`/`zh-cn`, `ZH_BG` for `zh-tw`).
    - External ID or title:
      - For episodes: `imdb_id` (parent or item `tt...`) or `tmdb_id` (parent or item), falling back to `film_name = ctx.query_title` (+ `year`), plus `season_number` and `episode_number` when available.
      - For movies: `imdb_id` (`tt...`) or `tmdb_id`, falling back to `film_name = ctx.query_title` (+ `year`).
  - Response handling:
    - Note that SubDL returns HTTP `200` with `{"status": false, "error": "can't find movie or tv"}` when zero matches exist: treat `"not found"` / `"can't find"` status-false responses as `Ok(Vec::new())` rather than an upstream error, while surfacing invalid-key / rate-limit errors (`status == false` with auth/quota message or HTTP `401`/`403`/`429`/`5xx`) as `SubDLError::Api`.
    - For each item in `subtitles`:
      - If `unpack_files` is non-empty, emit individual file entries (filtering to matching `(season, episode)` or `SxxExx` filename when `ctx.is_episode` and season/episode numbers are present) using their `/subtitle/...` path.
      - Otherwise emit the archive entry (`url` or `sub_dl_link` normalized to a relative `/subtitle/...` path), filtering out mismatched episode entries when `season`/`episode` fields disagree with `ctx`.
      - Prefix each valid path as `id: format!("sd:{sub_path}")` (`sub_path` starting with `/subtitle/`). Entries whose URL cannot be normalized to a safe `/subtitle/[A-Za-z0-9._/-]+` path are skipped.
- **Download (`download_with_key`):**
  - Validates the stripped `sd:` path strictly via `validate_subdl_path(path)`:
    - Must start with `/subtitle/` (or `subtitle/`, normalized to `/subtitle/...`).
    - Remaining characters must be non-empty ASCII `[A-Za-z0-9._/-]` with **no** `..`, `//`, `\`, `?`, `#`, `@`, or `:` segments.
    - Rejects anything else with `SubDLError::InvalidFileId` (`400 Bad Request`) — making SSRF impossible even if a client crafts an arbitrary `file_id`.
  - Fetches `GET {download_base_url}{validated_path}` with `User-Agent` and `x-api-key` header, streaming chunks with a hard `16 MiB` (`MAX_SUBTITLE_ARCHIVE_BYTES`) byte cap.

### 2.4 Pure-Rust Bounded `.zip` Extractor (`crates/kadr-server/src/subtitles/zip_extract.rs`)

Zero-dependency PKZIP extractor using `flate2::read::DeflateDecoder`:

1. **Detection:** Triggered whenever downloaded bytes start with local-file-header magic `b"PK\x03\x04"` (or `file_name` ends with `.zip` and contains a ZIP Central Directory). Non-ZIP payloads pass straight through unchanged.
2. **Central Directory Parsing:**
   - Scans backward (up to `65_557` bytes from EOF) for the End of Central Directory (`EOCD`) signature `0x06054b50` (`PK\x05\x06`).
   - Iterates `total_entries` (capped at `512` entries) from `cd_offset`, validating each Central Directory File Header (`0x02014b50`) and corresponding Local File Header (`0x04034b50`).
   - Rejects encrypted entries (general purpose bit `0` set), Zip64/unsupported compression methods (supports `0` = `Stored` and `8` = `Deflate`), and oversized entries (`uncompressed_size > MAX_SUBTITLE_TEXT_BYTES`).
3. **Best Subtitle Entry Selection (`select_best_zip_entry`):**
   - Considers only entries with subtitle extensions `.srt`, `.ass`, `.ssa`, `.vtt` (ignoring `__MACOSX/`, `.DS_Store`, `.nfo`, `.txt`, directories).
   - Scores entries:
     - If target `(season, episode)` is provided, strongly prefers entries matching `S{season:02}E{episode:02}` or `{season}x{episode:02}` (`+200`), and penalizes entries explicitly tagged with a *different* `SxxExx` (`-200`).
     - Prefers token overlap with the media item's `file_name` stem (`+10` per shared release token).
     - Prefers `.srt` / `.vtt` slightly over `.ass` / `.ssa` on ties (`+2`).
4. **Bounded Decompression:**
   - Decompresses via `std::io::Read::take(MAX_SUBTITLE_TEXT_BYTES as u64 + 1)` over either the raw slice (`Stored`) or `flate2::read::DeflateDecoder` (`Deflate`). If output exceeds `MAX_SUBTITLE_TEXT_BYTES`, aborts immediately with `ZipExtractError::TooLarge` (defeating falsified Central Directory uncompressed sizes / zip bombs).
   - Returns `ExtractedSubtitle { bytes: Vec<u8>, extension: &'static str, file_name: String }`.

### 2.5 Release-Aware Ranking & Unified Orchestration (`crates/kadr-server/src/subtitles/online.rs`)

`OnlineSubtitleService` owns `SettingsRepository`, `OpenSubtitlesClient`, and `SubDLClient`:

1. **Search Flow (`search_for_item`):**
   - Loads `StoredSubtitleSettings`.
   - Determines active providers:
     - `os_active = settings.opensubtitles.enabled && !settings.opensubtitles.api_key.is_empty()`
     - `sd_active = settings.subdl.enabled && !settings.subdl.api_key.is_empty()`
   - Computes effective search languages: explicit `?languages=` query list (normalized) if non-empty, else `settings.preferred_languages.clone()`.
   - If `!os_active && !sd_active`, returns immediately:
     ```json
     {
       "configured": false,
       "preferred_languages": ["en"],
       "providers": [],
       "matches": [],
       "warnings": []
     }
     ```
   - Runs active providers concurrently via `tokio::join!`.
   - **Partial-failure handling:**
     - If `1` of `2` active providers fails, logs a warning, appends `"OpenSubtitles search failed: ..."` (or `"SubDL search failed: ..."`) to `warnings`, and returns `200 OK` with the surviving provider's matches.
     - If *all* active providers fail, returns `Err` mapped to `502 Bad Gateway`.
   - **Filtering & Release-Aware Scoring (`rank_subtitle_matches`):**
     - If `settings.hearing_impaired == Exclude`, filters out `m.hearing_impaired == true`.
     - Tokenizes `ctx.file_name` (lowercased alphanumeric tokens excluding common container extensions) and each match's `release_name`.
     - Computes score:
       - Exact normalized stem match (`release_name` stem == `file_name` stem): `+100`
       - `ctx.release_group` token match (case-insensitive): `+45`
       - Resolution match (`2160p`/`4k`, `1080p`, `720p`, `480p`): `+20`
       - Source match (`bluray`/`bdrip`/`remux`, `web-dl`/`webdl`, `webrip`, `hdtv`): `+15`
       - Codec match (`x265`/`hevc`/`h265` vs `x264`/`avc`/`h264` vs `av1`): `+12`
       - Shared release tokens (`+4` each, capped at `+28`)
       - Episode `SxxExx` token presence when `ctx.is_episode`: `+30`
       - `HearingImpairedPreference::Prefer` bonus when `m.hearing_impaired`: `+15`
       - Preferred language order bonus: `+(12 - lang_idx * 2).max(0)`
       - Popularity tie-breaker: `(m.download_count as f64 + 1.0).log10() * 3.0` (`0..~18`) + `rating` (`0..5`)
     - Sorts descending by score (then `download_count` desc, then `id` asc for deterministic ordering) and caps at `60` results.

2. **Download Flow (`download_for_item`):**
   - Parses `body.file_id`:
     - `"os:<id>"` or bare numeric `"<digits>"` $\to$ routes to `OpenSubtitlesClient` (requires OpenSubtitles API key configured, else `400`).
     - `"sd:<path>"` $\to$ routes to `SubDLClient` (requires SubDL API key configured, validates `path`, else `400`).
     - Any other prefix/format $\to$ `400 Bad Request`.
   - Passes downloaded `(raw_bytes, upstream_filename)` through `extract_subtitle_payload(&raw_bytes, &upstream_filename, ctx.season, ctx.episode, &ctx.file_name)`:
     - Unpacks `.zip` if needed or validates direct subtitle bytes ($\le 16\text{ MiB}$).
     - Detects `SubtitleFormat` from the extracted filename extension (`.ass` / `.ssa` $\to$ `SubtitleFormat::Ass`, `.vtt` $\to$ `SubtitleFormat::Vtt`, default `.srt` $\to$ `SubtitleFormat::Srt`, plus content-header sniff `[Script Info]` $\to$ `Ass`, `WEBVTT` $\to$ `Vtt`).
   - Decodes legacy charsets to UTF-8 via `kadr_core::subtitles::decode_subtitle_bytes(&extracted.bytes, Some(&body.language))`.
   - Writes UTF-8 bytes to `<data_dir>/subtitles/{item_id}/{safe_file_stem}.{ext}` (`safe_file_stem` derived deterministically from provider + sanitized ID characters `[A-Za-z0-9_-]`, preventing path traversal on disk).
   - Creates `SubtitleTrack` with `source: SubtitleSource::Downloaded`, detected `SubtitleFormat`, normalized `language`, `title`, and publishes `SystemEvent::SubtitleDownloaded`.

### 2.6 HTTP API Summary (`crates/kadr-server/src/api/subtitle_routes.rs` & `api/mod.rs`)

- **New Admin Routes:**
  - `GET /api/v1/admin/settings/subtitles` (`RequireAdmin`) $\to$ `200 OK` `SubtitleSettingsResponse`
  - `PUT /api/v1/admin/settings/subtitles` (`RequireAdmin`) $\to$ `200 OK` `SubtitleSettingsResponse`
- **Extended Existing Search Response (`GET /api/v1/subtitles/{item_id}/search`):**
  ```json
  {
    "configured": true,
    "preferred_languages": ["en", "ar"],
    "providers": ["opensubtitles", "subdl"],
    "matches": [
      {
        "id": "sd:/subtitle/3197651-3213944.zip",
        "provider": "subdl",
        "language": "ar",
        "release_name": "Cairo.Station.1958.1080p.BluRay.x264",
        "hearing_impaired": false,
        "format": "srt",
        "download_count": 0,
        "rating": null
      }
    ],
    "warnings": []
  }
  ```
  *(100% additive: `configured` and `matches` keep their exact types and semantics.)*
- **Existing Download Endpoint (`POST /api/v1/subtitles/{item_id}/download`):**
  - Unchanged request/response JSON schema; routes `"os:..."`, legacy `"<digits>"`, and `"sd:..."` transparently through `OnlineSubtitleService`.

---

## 3. Frontend Architecture (`web/src/`)

### 3.1 API Client & Types (`web/src/types/index.ts` & `web/src/api/client.ts`)

1. **Types (`web/src/types/index.ts`):**
   - `export type SubtitleProvider = 'opensubtitles' | 'subdl';`
   - `export type HearingImpairedPreference = 'include' | 'prefer' | 'exclude';`
   - Add `provider?: SubtitleProvider;` to `SubtitleSearchResult` / `OnlineSubtitleMatch`.
   - Add `preferred_languages?: string[];`, `providers?: SubtitleProvider[];`, and `warnings?: string[];` to `OnlineSubtitleSearchResponse`.
   - Add `SubtitleProviderStatus`, `SubtitleSettings`, and `UpdateSubtitleSettingsPayload`:
     ```ts
     export interface SubtitleProviderStatus {
       enabled: boolean;
       api_key_configured: boolean;
       api_key_hint?: string | null;
     }

     export interface SubtitleSettings {
       preferred_languages: string[];
       hearing_impaired: HearingImpairedPreference;
       opensubtitles: SubtitleProviderStatus;
       subdl: SubtitleProviderStatus;
     }

     export interface UpdateSubtitleSettingsPayload {
       preferred_languages?: string[];
       hearing_impaired?: HearingImpairedPreference;
       opensubtitles_enabled?: boolean;
       opensubtitles_api_key?: string;
       subdl_enabled?: boolean;
       subdl_api_key?: string;
     }
     ```
2. **Client Methods (`web/src/api/client.ts`):**
   - `getSubtitleSettings(): Promise<SubtitleSettings>` (`GET /api/v1/admin/settings/subtitles`)
   - `updateSubtitleSettings(payload: UpdateSubtitleSettingsPayload): Promise<SubtitleSettings>` (`PUT /api/v1/admin/settings/subtitles`)

### 3.2 Admin `Subtitles` Tab (`web/src/components/admin/SubtitleSettingsPanel.tsx` & `AdminDashboard.tsx`)

1. **`AdminDashboard.tsx`:**
   - Extend `AdminTab` union with `'subtitles'`.
   - Add `Subtitles` tab button (with Lucide `Subtitles` icon) immediately after `Metadata & TMDb`.
   - Render `<SubtitleSettingsPanel />` when `activeTab === 'subtitles'`.
2. **`SubtitleSettingsPanel.tsx`:**
   - Loads settings on mount via `api.getSubtitleSettings()`.
   - **Global Preferences Card:**
     - **Preferred Subtitle Languages:** Text input (`id="subtitle-preferred-languages"`, comma-separated codes e.g. `en, ar`) plus interactive language preset chips (`en`, `ar`, `fr`, `es`, `de`, `ja`, `pt-br`, `zh`) that toggle codes into/out of the list while keeping at least 1 fallback (`en`) on save.
     - **Hearing-Impaired (SDH) Subtitles:** Segmented radio/button group (`Include`, `Prefer SDH`, `Exclude SDH`).
   - **OpenSubtitles.com Card:**
     - `Enable OpenSubtitles.com` checkbox toggle.
     - Configured badge (`Configured (••••abcd)` + `Clear Key` button calling `api.updateSubtitleSettings({ opensubtitles_api_key: '' })`) or `Not configured`.
     - Password input (`id="opensubtitles-api-key"`) with helper note (`Create a free API consumer key at opensubtitles.com/consumers`).
   - **SubDL.com Card:**
     - `Enable SubDL.com` checkbox toggle.
     - Configured badge (`Configured (••••abcd)` + `Clear Key` button calling `api.updateSubtitleSettings({ subdl_api_key: '' })`) or `Not configured`.
     - Password input (`id="subdl-api-key"`) with helper note (`Find your free API key at subdl.com/panel/api`).
   - **Submit Button:** `Save Subtitle Settings` — sends `preferred_languages`, `hearing_impaired`, `opensubtitles_enabled`, `subdl_enabled`, and only includes `opensubtitles_api_key` / `subdl_api_key` when the respective password input is non-empty.

### 3.3 Upgraded Search & Track Management UX (`CinemaPlayer.tsx`, `PlayerControls.tsx`, `ItemDetailsModal.tsx`)

1. **Provider-Neutral Copy & Server Default Languages:**
   - Update button/heading copy from `"Search OpenSubtitles"` / `"Search OpenSubtitles Online"` to `"Search Subtitles Online"`.
   - Change `PlayerControls` initial `searchLang` state from hardcoded `'en'` to `''` with placeholder `Languages (e.g. en, ar — leave blank for server default)...`, passing `searchLang.trim()` to `onSearchSubtitles` so an empty input lets the server apply `preferred_languages` (and if `preferred_languages` comes back in `OnlineSubtitleSearchResponse`, pre-fills `searchLang` on first search when blank so the user sees which languages were queried).
   - Extend `onSearchSubtitles` signature in `PlayerControlsProps` to accept either `SubtitleSearchResult[]` or `OnlineSubtitleSearchResponse` (backward-compatible union `Promise<SubtitleSearchResult[] | OnlineSubtitleSearchResponse>`) so existing unit tests mocking `onSearchSubtitles` with an array keep passing while `CinemaPlayer` passes the full `OnlineSubtitleSearchResponse` (`{ configured, matches, preferred_languages, warnings }`).
2. **Unconfigured Provider Guidance & Partial Warnings:**
   - When `configured === false`, both `PlayerControls` and `ItemDetailsModal` render an amber informational card:
     *"No online subtitle providers are configured. Add an OpenSubtitles or SubDL API key in Admin → Subtitles."*
   - When `warnings` is non-empty, display a subtle warning note above/below results so users know one provider was unreachable.
3. **Provider & SDH Result Badges:**
   - Each result row in `PlayerControls` and `ItemDetailsModal` displays:
     - Provider badge (`OpenSubtitles` or `SubDL`) when `match.provider` is present.
     - `SDH` badge when `match.hearing_impaired` is `true`.
4. **Delete Downloaded Subtitles in `ItemDetailsModal`:**
   - For tracks where `track.source === 'downloaded'`, render a `Remove downloaded subtitle` trash button calling `api.deleteSubtitle(track.id)` and refreshing `subtitles`, allowing users to remove out-of-sync online downloads directly from the Subtitles tab.

---

## 4. Error Handling & Security Matrix

| Scenario | Behavior |
|---|---|
| Neither provider enabled/configured | `GET /search` returns `200 OK` `{ configured: false, matches: [] }`; `POST /download` returns `400 Bad Request`. |
| One of two active providers fails (`429` / timeout / `5xx`) | `GET /search` logs warning, records message in `warnings`, and returns `200 OK` with surviving provider's ranked matches. |
| All active providers fail | `GET /search` returns `502 Bad Gateway` with descriptive error message. |
| Tampered `sd:` `file_id` (`sd:https://evil/...`, `sd:/subtitle/../../etc/passwd`) | `validate_subdl_path` rejects before any network call $\to$ `400 Bad Request`. |
| Zip bomb / oversized download (`>16 MiB` compressed or uncompressed) | Stream/decompressor aborts at `16 MiB + 1` byte $\to$ `502 Bad Gateway` / `ZipExtractError::TooLarge`. |
| Legacy `Windows-1256` Arabic or `Windows-1252` subtitle inside SubDL `.zip` | Extracted bytes pass through `decode_subtitle_bytes(&bytes, Some(&language))` and persist on disk as clean UTF-8. |
| Non-admin calls `/api/v1/admin/settings/subtitles` | `RequireAdmin` extractor rejects with `403 Forbidden` (`401` if unauthenticated); raw API keys never leave SQLite. |

---

## 5. Testing Strategy

1. **Rust Unit Tests (`crates/kadr-core` & `crates/kadr-server`):**
   - `kadr-core::subtitles`: `SubtitleProvider` serde roundtrip and default `Opensubtitles` deserialization on legacy `OnlineSubtitleMatch` JSON.
   - `subtitles::zip_extract`:
     - Single-file `Stored` (`method 0`) and `Deflate` (`method 8`) `.zip` archives.
     - Multi-episode season-pack `.zip` selecting `S01E02` over `S01E01` / `.nfo` / `__MACOSX`.
     - Corrupt archive rejection and `>16 MiB` zip-bomb limit enforcement (including spoofed small Central Directory `uncompressed_size`).
   - `subtitles::settings`:
     - Default settings, env-var fallback, explicit `""` key clearing overriding env vars, secret masking (`••••last4`), language list normalization/deduplication, and control-character rejection.
   - `subtitles::subdl` & `subtitles::opensubtitles`:
     - Mock Axum HTTP servers asserting exact query params (`imdb_id`, `tmdb_id`, `season_number`, `episode_number`, `languages`, `unpack=1`), `status: false` "not found" empty-match handling, `validate_subdl_path` SSRF rejection, and `.zip` download bytes.
   - `subtitles::online`:
     - Concurrent `OpenSubtitles` + `SubDL` merge, release-group/resolution/codec scoring order, `HearingImpairedPreference` (`Include`, `Prefer`, `Exclude`), and partial-failure resilience when one upstream returns `500`/`429`.
2. **Rust E2E Integration Tests (`tests/e2e_subtitles_test.rs`):**
   - `GET` / `PUT /api/v1/admin/settings/subtitles` RBAC (`403` standard user, `200` admin, masked hints, live hot-reload).
   - End-to-end dual-provider search + SubDL `.zip` containing a `Windows-1256` Arabic `.srt` $\to$ `POST /download` $\to$ UTF-8 file on disk + valid UTF-8 WebVTT from `GET /api/v1/subtitles/{id}/stream.vtt`.
3. **Frontend Vitest Suite (`web/src/`):**
   - `client.test.ts`: `getSubtitleSettings` and `updateSubtitleSettings`.
   - `SubtitleSettingsPanel.test.tsx`: loading, language preset chip toggling, SDH selector, saving keys, masked hint display, and `Clear Key` actions for OpenSubtitles and SubDL.
   - `AdminDashboard.test.tsx`: switching to `Subtitles` tab and rendering `SubtitleSettingsPanel`.
   - `PlayerControls.test.tsx`, `CinemaPlayer.test.tsx`, and `BrowseScreen.test.tsx`: provider-neutral labels, `configured: false` guidance banner, `OpenSubtitles`/`SubDL` + `SDH` result badges, and deleting downloaded subtitle tracks in `ItemDetailsModal`.
4. **Documentation (`README.md`, `docs/CLIENT_GUIDE.md`, `packaging/systemd/kadr.env.example`):**
   - Document Admin `Subtitles` settings, `OpenSubtitles` + `SubDL` provider support, and optional `KADR_OPENSUBTITLES_API_KEY` / `KADR_SUBDL_API_KEY` bootstrap env vars.
