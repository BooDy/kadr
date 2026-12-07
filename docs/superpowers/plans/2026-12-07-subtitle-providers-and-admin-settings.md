# Persisted OpenSubtitles + SubDL Providers & Admin Subtitle Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver `v0.6` Part 2 by adding SQLite-persisted `OpenSubtitles.com` and `SubDL.com` subtitle provider settings with live Admin UI management, concurrent release-aware multi-provider search, SSRF-safe download routing with zero-dependency `.zip` extraction, and upgraded search/delete UX in `CinemaPlayer` and `ItemDetailsModal`.

**Architecture:** Extend `kadr-core` with `SubtitleProvider` and `OnlineSubtitleMatch.provider`; build pure-Rust bounded `.zip` extraction (`zip_extract.rs`, using existing `flate2::read::DeflateDecoder`) and `SettingsRepository`-backed subtitle settings (`subtitles/settings.rs`) in `kadr-server`; implement `SubDLClient` (`subdl.rs`), context-aware `OpenSubtitlesClient` methods, and `OnlineSubtitleService` (`online.rs`) for concurrent search, release-aware scoring, and format-preserving UTF-8 downloads; expose `GET`/`PUT /api/v1/admin/settings/subtitles` and upgrade `AdminDashboard`, `SubtitleSettingsPanel`, `PlayerControls`, `CinemaPlayer`, and `ItemDetailsModal`.

**Tech Stack:** Rust (`kadr-core`, `kadr-server`, `axum`, `reqwest` with `rustls-tls`, `flate2`, `deadpool-sqlite`), React 19 + TypeScript 5 + Tailwind CSS + Vitest + React Testing Library.

## Global Constraints

- **Zero New Cargo or npm Dependencies:** Do NOT add any new crate to `Cargo.toml` or package to `web/package.json`. Reuse `flate2::read::DeflateDecoder` for `.zip` decompression and `reqwest` (`rustls-tls`) for HTTPS requests.
- **Zero Database Schema Migrations:** Store all subtitle settings in the existing `settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)` SQLite table via `SettingsRepository`.
- **On-Demand Only (Quota Safe):** Online subtitle search and download execute strictly on explicit user request; never auto-download subtitles during library scans.
- **Bounded Memory (`16 MiB`) & Zero SSRF Surface:** Enforce `MAX_SUBTITLE_TEXT_BYTES = 16 * 1024 * 1024` (`16 MiB`) on both HTTP download responses and uncompressed `.zip` entries (using `Read::take(limit + 1)`), and strictly validate SubDL `sd:` paths against `^/?subtitle/[A-Za-z0-9._/-]+$` with no `..`, `//`, `\`, `?`, `#`, `@`, or `:` before joining onto `SubDLClient`'s configured `download_base_url`.
- **Never Leak Raw API Keys:** Never return raw API keys in HTTP responses or `tracing` log fields; mask configured hints as `••••<last4>` (or `••••` when `< 8` chars).
- **Backward Compatibility:** `OpenSubtitlesClient::new`, `is_configured`, `search`, and `download` must continue to work, and `POST /api/v1/subtitles/{item_id}/download` must accept `"os:<digits>"`, legacy bare `"<digits>"`, and `"sd:/subtitle/..."`.
- **Work Directly on `main`:** Commit each completed task directly on `main` (no git worktrees).

---

## File Map

- **Modify:** `crates/kadr-core/src/subtitles.rs` — Add `SubtitleProvider` enum (`Opensubtitles`, `Subdl`) and `#[serde(default)] pub provider: SubtitleProvider` on `OnlineSubtitleMatch`.
- **Create:** `crates/kadr-server/src/subtitles/zip_extract.rs` — Pure-Rust bounded PKZIP Central Directory reader + `Stored` / `Deflate` (`flate2::read::DeflateDecoder`) subtitle extractor with `SxxExx` & filename-token matching and `16 MiB` zip-bomb protection.
- **Create:** `crates/kadr-server/src/subtitles/settings.rs` — `HearingImpairedPreference`, `ProviderSettingsStatus`, `StoredProviderSettings`, `StoredSubtitleSettings`, `SubtitleSettingsResponse`, `SubtitleSettingsUpdate`, language normalization (`normalize_language_code`, `parse_language_list`), API key masking, env-var fallback (`KADR_OPENSUBTITLES_API_KEY`, `KADR_SUBDL_API_KEY`), `load_subtitle_settings`, and `update_subtitle_settings`.
- **Modify:** `crates/kadr-server/src/subtitles/opensubtitles.rs` — Dynamic `CARGO_PKG_VERSION` `USER_AGENT`, `SubtitleSearchContext`-aware `search_with_context` (`imdb_id`, `tmdb_id`, `parent_imdb_id`, `parent_tmdb_id`, `season_number`, `episode_number`, `type`), `download_with_key` accepting `"os:<id>"` and bare `"<id>"` with `16 MiB` response limit, and `api_key()` / `base_url()` accessors.
- **Create:** `crates/kadr-server/src/subtitles/subdl.rs` — `SubDLClient` & `SubDLError` for `api.subdl.com/api/v1/subtitles` (`unpack=1`, `imdb_id`/`tmdb_id`/`film_name`, episode filtering, "not found" graceful empty handling) and SSRF-safe `dl.subdl.com/subtitle/...` downloading (`validate_subdl_path`, `16 MiB` stream cap).
- **Create:** `crates/kadr-server/src/subtitles/online.rs` — `SubtitleSearchContext::from_item`, `OnlineSubtitleService`, concurrent `tokio::join!` provider fan-out with partial-failure `warnings`, release-aware `rank_subtitle_matches`, `.zip`/direct payload extraction, format detection (`.srt`/`.ass`/`.vtt`), and safe disk filename generation.
- **Modify:** `crates/kadr-server/src/subtitles/mod.rs` — Export `online`, `opensubtitles`, `service`, `settings`, `subdl`, and `zip_extract` public types.
- **Modify:** `crates/kadr-server/src/api/subtitle_routes.rs` — Add `get_subtitle_settings` & `put_subtitle_settings` (`RequireAdmin`), extend `OnlineSubtitleSearchResponse` (`preferred_languages`, `providers`, `warnings`), and route `search_online_subtitles` & `download_subtitle` through `OnlineSubtitleService` with format-accurate UTF-8 persistence.
- **Modify:** `crates/kadr-server/src/api/mod.rs` — Instantiate `OnlineSubtitleService` in `create_router_with_ingest` (preserving injected `opensubtitles_client` fallback for existing tests) and mount `/api/v1/admin/settings/subtitles`.
- **Modify:** `crates/kadr-server/tests/subtitle_routes_test.rs` & `tests/e2e_subtitles_test.rs` — Update/extend integration & E2E tests for `"os:<id>"` + legacy `"<id>"` compatibility, admin settings RBAC + live hot-reload, dual-provider search, and SubDL `.zip` Windows-1256 Arabic download $\to$ UTF-8 WebVTT streaming.
- **Modify:** `web/src/types/index.ts` & `web/src/api/client.ts` & `web/src/api/client.test.ts` — Add `SubtitleProvider`, `HearingImpairedPreference`, `SubtitleSettings`, `UpdateSubtitleSettingsPayload`, `getSubtitleSettings`, and `updateSubtitleSettings`.
- **Create:** `web/src/components/admin/SubtitleSettingsPanel.tsx` & `web/src/components/admin/SubtitleSettingsPanel.test.tsx` — Admin configuration UI for preferred languages, SDH preference, OpenSubtitles API key, and SubDL API key.
- **Modify:** `web/src/components/admin/AdminDashboard.tsx` & `web/src/components/admin/AdminDashboard.test.tsx` — Add `'subtitles'` tab to `AdminDashboard`.
- **Modify:** `web/src/components/player/PlayerControls.tsx`, `web/src/components/player/CinemaPlayer.tsx`, `web/src/components/browse/ItemDetailsModal.tsx`, and their Vitest suites (`PlayerControls.test.tsx`, `CinemaPlayer.test.tsx`, `BrowseScreen.test.tsx`) + docs (`README.md`, `docs/CLIENT_GUIDE.md`, `packaging/systemd/kadr.env.example`).

---

### Task 1: `SubtitleProvider`, Pure-Rust Bounded `.zip` Extractor & Persisted Subtitle Settings (`kadr-core` & `kadr-server`)

**Files:**
- Modify: `crates/kadr-core/src/subtitles.rs:120-177`
- Create: `crates/kadr-server/src/subtitles/zip_extract.rs`
- Create: `crates/kadr-server/src/subtitles/settings.rs`
- Modify: `crates/kadr-server/src/subtitles/mod.rs`

**Interfaces:**
- Consumes: `kadr_storage::repos::SettingsRepository`, `flate2::read::DeflateDecoder`, `crate::subtitles::MAX_SUBTITLE_TEXT_BYTES`
- Produces:
  - `kadr_core::subtitles::SubtitleProvider` (`Opensubtitles`, `Subdl`, `as_str(&self) -> &'static str`, `display_name(&self) -> &'static str`) and `OnlineSubtitleMatch.provider: SubtitleProvider`
  - `kadr_server::subtitles::zip_extract::{ExtractedSubtitle, ZipExtractError, is_zip_bytes, extract_subtitle_payload}`
  - `kadr_server::subtitles::settings::{HearingImpairedPreference, ProviderSettingsStatus, StoredProviderSettings, StoredSubtitleSettings, SubtitleSettingsResponse, SubtitleSettingsUpdate, normalize_language_code, parse_language_list, mask_api_key, load_subtitle_settings, load_subtitle_settings_with_env, update_subtitle_settings}`

- [ ] **Step 1: Add `SubtitleProvider` and unit tests in `crates/kadr-core/src/subtitles.rs`**

Update `OnlineSubtitleMatch` and add `SubtitleProvider` in `crates/kadr-core/src/subtitles.rs`:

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

impl std::fmt::Display for SubtitleProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Match candidate returned from online subtitle provider search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnlineSubtitleMatch {
    pub id: String,
    #[serde(default)]
    pub provider: SubtitleProvider,
    pub language: String,
    pub release_name: Option<String>,
    pub hearing_impaired: bool,
    pub format: String,
    pub download_count: u32,
    pub rating: Option<f32>,
}
```

And add a test inside `crates/kadr-core/src/subtitles.rs`'s `mod tests`:

```rust
    #[test]
    fn test_subtitle_provider_serde_and_backward_compat_default() {
        let legacy_json = r#"{
            "id": "98765",
            "language": "en",
            "release_name": "Inception.2010.1080p",
            "hearing_impaired": false,
            "format": "srt",
            "download_count": 42,
            "rating": 9.0
        }"#;
        let parsed: OnlineSubtitleMatch = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.provider, SubtitleProvider::Opensubtitles);
        assert_eq!(parsed.provider.display_name(), "OpenSubtitles");

        let subdl_match = OnlineSubtitleMatch {
            id: "sd:/subtitle/123.zip".to_string(),
            provider: SubtitleProvider::Subdl,
            language: "ar".to_string(),
            release_name: Some("Cairo.Station.1958".to_string()),
            hearing_impaired: true,
            format: "srt".to_string(),
            download_count: 10,
            rating: None,
        };
        let serialized = serde_json::to_value(&subdl_match).unwrap();
        assert_eq!(serialized["provider"], "subdl");
        assert_eq!(SubtitleProvider::Subdl.display_name(), "SubDL");
    }
```

- [ ] **Step 2: Create `crates/kadr-server/src/subtitles/zip_extract.rs` with TDD tests (Stored, Deflate, multi-episode pack `SxxExx`, zip-bomb rejection, format detection)**

Create `crates/kadr-server/src/subtitles/zip_extract.rs`:

```rust
use std::io::Read;
use std::path::Path;

use flate2::read::DeflateDecoder;
use kadr_core::subtitles::SubtitleFormat;

use crate::subtitles::MAX_SUBTITLE_TEXT_BYTES;

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CD_HEADER_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_HEADER_SIGNATURE: u32 = 0x0403_4b50;
const MAX_ZIP_ENTRIES: usize = 512;
const MAX_EOCD_SEARCH_WINDOW: usize = 65_557;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedSubtitle {
    pub bytes: Vec<u8>,
    pub format: SubtitleFormat,
    pub extension: &'static str,
    pub file_name: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ZipExtractError {
    #[error("Subtitle payload is empty")]
    EmptyPayload,
    #[error("Subtitle payload exceeds 16 MiB size limit")]
    TooLarge,
    #[error("Invalid or corrupted ZIP archive: {0}")]
    InvalidArchive(String),
    #[error("Unsupported ZIP compression method {0}")]
    UnsupportedCompression(u16),
    #[error("No supported subtitle file (.srt, .ass, .ssa, .vtt) found in archive")]
    NoSubtitleFound,
}

pub fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04"
}

/// Extracts subtitle bytes and format from either a `.zip` archive or raw text bytes.
pub fn extract_subtitle_payload(
    raw_bytes: &[u8],
    upstream_file_name: &str,
    target_season: Option<u32>,
    target_episode: Option<u32>,
    media_file_name: &str,
) -> Result<ExtractedSubtitle, ZipExtractError> {
    if raw_bytes.is_empty() {
        return Err(ZipExtractError::EmptyPayload);
    }
    if raw_bytes.len() as u64 > MAX_SUBTITLE_TEXT_BYTES {
        return Err(ZipExtractError::TooLarge);
    }

    if is_zip_bytes(raw_bytes)
        || upstream_file_name
            .trim()
            .to_ascii_lowercase()
            .ends_with(".zip")
    {
        if !is_zip_bytes(raw_bytes) {
            return Err(ZipExtractError::InvalidArchive(
                "Missing PKZIP local header signature".to_string(),
            ));
        }
        return extract_from_zip(raw_bytes, target_season, target_episode, media_file_name);
    }

    let (format, extension) = detect_subtitle_format(upstream_file_name, raw_bytes);
    Ok(ExtractedSubtitle {
        bytes: raw_bytes.to_vec(),
        format,
        extension,
        file_name: upstream_file_name.to_string(),
    })
}

pub fn detect_subtitle_format(file_name: &str, bytes: &[u8]) -> (SubtitleFormat, &'static str) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());

    match ext.as_deref() {
        Some("ass") | Some("ssa") => return (SubtitleFormat::Ass, "ass"),
        Some("vtt") => return (SubtitleFormat::Vtt, "vtt"),
        Some("srt") => return (SubtitleFormat::Srt, "srt"),
        _ => {}
    }

    let head_len = bytes.len().min(256);
    let head = String::from_utf8_lossy(&bytes[..head_len]);
    let trimmed = head.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("WEBVTT") {
        (SubtitleFormat::Vtt, "vtt")
    } else if trimmed.starts_with("[Script Info]") || trimmed.contains("\n[V4+ Styles]") {
        (SubtitleFormat::Ass, "ass")
    } else {
        (SubtitleFormat::Srt, "srt")
    }
}

#[derive(Debug)]
struct ZipCdEntry {
    name: String,
    compression_method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let slice = buf.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let slice = buf.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn find_eocd_offset(bytes: &[u8]) -> Result<usize, ZipExtractError> {
    if bytes.len() < 22 {
        return Err(ZipExtractError::InvalidArchive(
            "Archive shorter than 22-byte EOCD record".to_string(),
        ));
    }
    let min_pos = bytes.len().saturating_sub(MAX_EOCD_SEARCH_WINDOW);
    let max_pos = bytes.len() - 22;
    for pos in (min_pos..=max_pos).rev() {
        if read_u32_le(bytes, pos) == Some(EOCD_SIGNATURE) {
            let comment_len = read_u16_le(bytes, pos + 20).unwrap_or(0) as usize;
            if pos + 22 + comment_len == bytes.len() {
                return Ok(pos);
            }
        }
    }
    // Fallback without strict comment-end match in case of trailing padding bytes
    for pos in (min_pos..=max_pos).rev() {
        if read_u32_le(bytes, pos) == Some(EOCD_SIGNATURE) {
            return Ok(pos);
        }
    }
    Err(ZipExtractError::InvalidArchive(
        "End of Central Directory (EOCD) signature not found".to_string(),
    ))
}

fn parse_central_directory(bytes: &[u8]) -> Result<Vec<ZipCdEntry>, ZipExtractError> {
    let eocd_pos = find_eocd_offset(bytes)?;
    let total_entries = read_u16_le(bytes, eocd_pos + 10).ok_or_else(|| {
        ZipExtractError::InvalidArchive("Truncated EOCD entry count".to_string())
    })? as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16).ok_or_else(|| {
        ZipExtractError::InvalidArchive("Truncated EOCD offset".to_string())
    })? as usize;

    if total_entries == 0 {
        return Err(ZipExtractError::NoSubtitleFound);
    }
    if total_entries > MAX_ZIP_ENTRIES {
        return Err(ZipExtractError::InvalidArchive(format!(
            "ZIP contains {total_entries} entries (max {MAX_ZIP_ENTRIES})"
        )));
    }
    if cd_offset >= bytes.len() {
        return Err(ZipExtractError::InvalidArchive(
            "Central Directory offset out of bounds".to_string(),
        ));
    }

    let mut entries = Vec::with_capacity(total_entries);
    let mut cursor = cd_offset;

    for _ in 0..total_entries {
        if read_u32_le(bytes, cursor) != Some(CD_HEADER_SIGNATURE) {
            return Err(ZipExtractError::InvalidArchive(
                "Invalid Central Directory file header signature".to_string(),
            ));
        }
        let flags = read_u16_le(bytes, cursor + 8).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD flags".to_string())
        })?;
        if (flags & 0x0001) != 0 {
            return Err(ZipExtractError::InvalidArchive(
                "Encrypted ZIP entries are not supported".to_string(),
            ));
        }
        let compression_method = read_u16_le(bytes, cursor + 10).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD method".to_string())
        })?;
        let compressed_size = read_u32_le(bytes, cursor + 20).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD compressed size".to_string())
        })? as usize;
        let uncompressed_size = read_u32_le(bytes, cursor + 24).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD uncompressed size".to_string())
        })? as usize;
        let name_len = read_u16_le(bytes, cursor + 28).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD name length".to_string())
        })? as usize;
        let extra_len = read_u16_le(bytes, cursor + 30).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD extra length".to_string())
        })? as usize;
        let comment_len = read_u16_le(bytes, cursor + 32).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD comment length".to_string())
        })? as usize;
        let local_header_offset = read_u32_le(bytes, cursor + 42).ok_or_else(|| {
            ZipExtractError::InvalidArchive("Truncated CD local header offset".to_string())
        })? as usize;

        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| ZipExtractError::InvalidArchive("CD name overflow".to_string()))?;
        let name_bytes = bytes.get(name_start..name_end).ok_or_else(|| {
            ZipExtractError::InvalidArchive("CD file name out of bounds".to_string())
        })?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();

        cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| ZipExtractError::InvalidArchive("CD cursor overflow".to_string()))?;

        entries.push(ZipCdEntry {
            name,
            compression_method,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
    }

    Ok(entries)
}

fn tokenize_stem(name: &str) -> Vec<String> {
    let base = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    base.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 2)
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

fn extract_episode_marker(lower_name: &str) -> Option<(u32, u32)> {
    let bytes = lower_name.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Match s01e02 / s1e2
        if bytes[i] == b's' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < bytes.len() && bytes[j] == b'e' {
                let mut k = j + 1;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > j + 1 && (k == bytes.len() || !bytes[k].is_ascii_alphanumeric()) {
                    if let (Ok(s), Ok(e)) = (
                        lower_name[i + 1..j].parse::<u32>(),
                        lower_name[j + 1..k].parse::<u32>(),
                    ) {
                        return Some((s, e));
                    }
                }
            }
        }
        // Match 1x02 / 01x02
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i && j - i <= 2 && j < bytes.len() && bytes[j] == b'x' {
                let mut k = j + 1;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > j + 1
                    && k - (j + 1) <= 3
                    && (k == bytes.len() || !bytes[k].is_ascii_alphanumeric())
                {
                    if let (Ok(s), Ok(e)) = (
                        lower_name[i..j].parse::<u32>(),
                        lower_name[j + 1..k].parse::<u32>(),
                    ) {
                        return Some((s, e));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn subtitle_extension_info(entry_name: &str) -> Option<(SubtitleFormat, &'static str, i32)> {
    if entry_name.ends_with('/') || entry_name.ends_with('\\') {
        return None;
    }
    let normalized = entry_name.replace('\\', "/");
    if normalized.starts_with("__MACOSX/")
        || normalized.contains("/__MACOSX/")
        || normalized
            .rsplit('/')
            .next()
            .is_some_and(|base| base.starts_with("._") || base == ".DS_Store")
    {
        return None;
    }
    let ext = Path::new(&normalized)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some((SubtitleFormat::Srt, "srt", 3)),
        "vtt" => Some((SubtitleFormat::Vtt, "vtt", 2)),
        "ass" | "ssa" => Some((SubtitleFormat::Ass, "ass", 1)),
        _ => None,
    }
}

fn extract_from_zip(
    bytes: &[u8],
    target_season: Option<u32>,
    target_episode: Option<u32>,
    media_file_name: &str,
) -> Result<ExtractedSubtitle, ZipExtractError> {
    let entries = parse_central_directory(bytes)?;
    let media_tokens = tokenize_stem(media_file_name);

    let mut best: Option<(&ZipCdEntry, SubtitleFormat, &'static str, i32)> = None;

    for entry in &entries {
        let Some((fmt, ext, ext_bonus)) = subtitle_extension_info(&entry.name) else {
            continue;
        };

        let lower_name = entry.name.to_ascii_lowercase();
        let mut score = ext_bonus;

        if let (Some(ts), Some(te)) = (target_season, target_episode) {
            if let Some((es, ee)) = extract_episode_marker(&lower_name) {
                if es == ts && ee == te {
                    score += 200;
                } else {
                    score -= 200;
                }
            }
        } else if let Some(te) = target_episode {
            if let Some((_es, ee)) = extract_episode_marker(&lower_name) {
                if ee == te {
                    score += 120;
                } else {
                    score -= 120;
                }
            }
        }

        let entry_tokens = tokenize_stem(&entry.name);
        for tok in &media_tokens {
            if entry_tokens.iter().any(|et| et == tok) {
                score += 10;
            }
        }

        match best {
            Some((_, _, _, best_score)) if score <= best_score => {}
            _ => best = Some((entry, fmt, ext, score)),
        }
    }

    let Some((chosen, format, extension, _)) = best else {
        return Err(ZipExtractError::NoSubtitleFound);
    };

    if chosen.uncompressed_size as u64 > MAX_SUBTITLE_TEXT_BYTES {
        return Err(ZipExtractError::TooLarge);
    }

    let lh_offset = chosen.local_header_offset;
    if read_u32_le(bytes, lh_offset) != Some(LOCAL_HEADER_SIGNATURE) {
        return Err(ZipExtractError::InvalidArchive(
            "Invalid Local File Header signature".to_string(),
        ));
    }
    let lh_name_len = read_u16_le(bytes, lh_offset + 26).ok_or_else(|| {
        ZipExtractError::InvalidArchive("Truncated local header name length".to_string())
    })? as usize;
    let lh_extra_len = read_u16_le(bytes, lh_offset + 28).ok_or_else(|| {
        ZipExtractError::InvalidArchive("Truncated local header extra length".to_string())
    })? as usize;

    let data_start = lh_offset
        .checked_add(30)
        .and_then(|v| v.checked_add(lh_name_len))
        .and_then(|v| v.checked_add(lh_extra_len))
        .ok_or_else(|| ZipExtractError::InvalidArchive("Local header data overflow".to_string()))?;
    let data_end = data_start
        .checked_add(chosen.compressed_size)
        .ok_or_else(|| ZipExtractError::InvalidArchive("Compressed size overflow".to_string()))?;
    let compressed_slice = bytes.get(data_start..data_end).ok_or_else(|| {
        ZipExtractError::InvalidArchive("Compressed payload out of bounds".to_string())
    })?;

    let decompressed = match chosen.compression_method {
        0 => {
            if compressed_slice.len() as u64 > MAX_SUBTITLE_TEXT_BYTES {
                return Err(ZipExtractError::TooLarge);
            }
            compressed_slice.to_vec()
        }
        8 => {
            let cap_hint = chosen.uncompressed_size.min(256 * 1024);
            let mut out = Vec::with_capacity(cap_hint);
            let decoder = DeflateDecoder::new(compressed_slice);
            let mut bounded = decoder.take(MAX_SUBTITLE_TEXT_BYTES + 1);
            bounded.read_to_end(&mut out).map_err(|e| {
                ZipExtractError::InvalidArchive(format!("Deflate decompression failed: {e}"))
            })?;
            if out.len() as u64 > MAX_SUBTITLE_TEXT_BYTES {
                return Err(ZipExtractError::TooLarge);
            }
            out
        }
        other => return Err(ZipExtractError::UnsupportedCompression(other)),
    };

    if decompressed.is_empty() {
        return Err(ZipExtractError::EmptyPayload);
    }

    let clean_base_name = chosen
        .name
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(&chosen.name)
        .to_string();

    Ok(ExtractedSubtitle {
        bytes: decompressed,
        format,
        extension,
        file_name: clean_base_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    /// Minimal test helper to construct valid single- or multi-entry PKZIP archives in memory.
    fn build_test_zip(entries: &[(&str, u16, &[u8], Option<u32>)]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut cd = Vec::new();

        for &(name, method, raw_data, spoofed_uncompressed_len) in entries {
            let compressed: Vec<u8> = match method {
                0 => raw_data.to_vec(),
                8 => {
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
                    enc.write_all(raw_data).unwrap();
                    enc.finish().unwrap()
                }
                _ => panic!("unsupported test zip method"),
            };

            let local_offset = archive.len() as u32;
            let uncomp_len = spoofed_uncompressed_len.unwrap_or(raw_data.len() as u32);
            let comp_len = compressed.len() as u32;
            let name_bytes = name.as_bytes();

            // Local file header (30 bytes + name + data)
            archive.extend_from_slice(&LOCAL_HEADER_SIGNATURE.to_le_bytes());
            archive.extend_from_slice(&20u16.to_le_bytes()); // version needed
            archive.extend_from_slice(&0u16.to_le_bytes()); // flags
            archive.extend_from_slice(&method.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes()); // mod time
            archive.extend_from_slice(&0u16.to_le_bytes()); // mod date
            archive.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by extractor)
            archive.extend_from_slice(&comp_len.to_le_bytes());
            archive.extend_from_slice(&uncomp_len.to_le_bytes());
            archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes()); // extra len
            archive.extend_from_slice(name_bytes);
            archive.extend_from_slice(&compressed);

            // Central directory header (46 bytes + name)
            cd.extend_from_slice(&CD_HEADER_SIGNATURE.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&0u16.to_le_bytes()); // flags
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // mod time
            cd.extend_from_slice(&0u16.to_le_bytes()); // mod date
            cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
            cd.extend_from_slice(&comp_len.to_le_bytes());
            cd.extend_from_slice(&uncomp_len.to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
            cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = archive.len() as u32;
        let cd_size = cd.len() as u32;
        archive.extend_from_slice(&cd);

        // EOCD (22 bytes)
        archive.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&cd_size.to_le_bytes());
        archive.extend_from_slice(&cd_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());

        archive
    }

    #[test]
    fn test_extract_stored_and_deflated_single_srt_zip() {
        let srt = b"1\n00:00:01,000 --> 00:00:03,000\nHello from SubDL ZIP!\n";
        for method in [0u16, 8u16] {
            let zip = build_test_zip(&[("Inception.2010.1080p.BluRay.srt", method, srt, None)]);
            let extracted =
                extract_subtitle_payload(&zip, "3197651.zip", None, None, "Inception.2010.mkv")
                    .unwrap();
            assert_eq!(extracted.bytes, srt);
            assert_eq!(extracted.format, SubtitleFormat::Srt);
            assert_eq!(extracted.extension, "srt");
            assert_eq!(extracted.file_name, "Inception.2010.1080p.BluRay.srt");
        }
    }

    #[test]
    fn test_extract_selects_matching_episode_from_season_pack_and_ignores_junk() {
        let ep1 = b"1\n00:00:01,000 --> 00:00:02,000\nEpisode 1\n";
        let ep2 = b"[Script Info]\nTitle: Episode 2\n";
        let zip = build_test_zip(&[
            ("__MACOSX/._Breaking.Bad.S01E02.srt", 8, ep1, None),
            ("README.nfo", 0, b"release info", None),
            ("Subtitles/Breaking.Bad.S01E01.1080p.srt", 8, ep1, None),
            ("Subtitles/Breaking.Bad.S01E02.1080p.ass", 8, ep2, None),
        ]);

        let extracted = extract_subtitle_payload(
            &zip,
            "pack.zip",
            Some(1),
            Some(2),
            "Breaking.Bad.S01E02.1080p.BluRay.mkv",
        )
        .unwrap();
        assert_eq!(extracted.bytes, ep2);
        assert_eq!(extracted.format, SubtitleFormat::Ass);
        assert_eq!(extracted.extension, "ass");
        assert_eq!(extracted.file_name, "Breaking.Bad.S01E02.1080p.ass");
    }

    #[test]
    fn test_extract_rejects_spoofed_deflate_zip_bomb_above_16_mib() {
        let oversized = vec![b'A'; (MAX_SUBTITLE_TEXT_BYTES as usize) + 1024];
        // Spoof uncompressed_size in Central Directory as 128 bytes to test Read::take bomb guard
        let bomb_zip = build_test_zip(&[("bomb.srt", 8, &oversized, Some(128))]);
        let err =
            extract_subtitle_payload(&bomb_zip, "bomb.zip", None, None, "movie.mkv").unwrap_err();
        assert_eq!(err, ZipExtractError::TooLarge);
    }

    #[test]
    fn test_passthrough_raw_non_zip_subtitle_bytes() {
        let vtt = b"WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nDirect VTT\n";
        let extracted =
            extract_subtitle_payload(vtt, "direct.vtt", None, None, "movie.mp4").unwrap();
        assert_eq!(extracted.format, SubtitleFormat::Vtt);
        assert_eq!(extracted.extension, "vtt");
        assert_eq!(extracted.bytes, vtt);
    }
}
```

- [ ] **Step 3: Create `crates/kadr-server/src/subtitles/settings.rs` with TDD unit tests**

Create `crates/kadr-server/src/subtitles/settings.rs`:

```rust
use kadr_storage::repos::SettingsRepository;
use serde::{Deserialize, Serialize};

pub const KEY_SUBTITLES_PREFERRED_LANGUAGES: &str = "subtitles.preferred_languages";
pub const KEY_SUBTITLES_HEARING_IMPAIRED: &str = "subtitles.hearing_impaired";
pub const KEY_OPENSUBTITLES_ENABLED: &str = "subtitles.opensubtitles.enabled";
pub const KEY_OPENSUBTITLES_API_KEY: &str = "subtitles.opensubtitles.api_key";
pub const KEY_SUBDL_ENABLED: &str = "subtitles.subdl.enabled";
pub const KEY_SUBDL_API_KEY: &str = "subtitles.subdl.api_key";

pub const ENV_OPENSUBTITLES_API_KEY: &str = "KADR_OPENSUBTITLES_API_KEY";
pub const ENV_SUBDL_API_KEY: &str = "KADR_SUBDL_API_KEY";
pub const MAX_PREFERRED_LANGUAGES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HearingImpairedPreference {
    #[default]
    Include,
    Prefer,
    Exclude,
}

impl HearingImpairedPreference {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Prefer => "prefer",
            Self::Exclude => "exclude",
        }
    }

    pub fn parse_stored(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "include" => Some(Self::Include),
            "prefer" => Some(Self::Prefer),
            "exclude" => Some(Self::Exclude),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredProviderSettings {
    pub enabled: bool,
    pub api_key: String,
}

impl StoredProviderSettings {
    pub fn is_active(&self) -> bool {
        self.enabled && !self.api_key.trim().is_empty()
    }

    pub fn to_status(&self) -> ProviderSettingsStatus {
        let trimmed = self.api_key.trim();
        let configured = !trimmed.is_empty();
        ProviderSettingsStatus {
            enabled: self.enabled,
            api_key_configured: configured,
            api_key_hint: if configured {
                Some(mask_api_key(trimmed))
            } else {
                None
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSubtitleSettings {
    pub preferred_languages: Vec<String>,
    pub hearing_impaired: HearingImpairedPreference,
    pub opensubtitles: StoredProviderSettings,
    pub subdl: StoredProviderSettings,
}

impl Default for StoredSubtitleSettings {
    fn default() -> Self {
        Self {
            preferred_languages: vec!["en".to_string()],
            hearing_impaired: HearingImpairedPreference::Include,
            opensubtitles: StoredProviderSettings::default(),
            subdl: StoredProviderSettings::default(),
        }
    }
}

impl StoredSubtitleSettings {
    pub fn to_response(&self) -> SubtitleSettingsResponse {
        SubtitleSettingsResponse {
            preferred_languages: self.preferred_languages.clone(),
            hearing_impaired: self.hearing_impaired,
            opensubtitles: self.opensubtitles.to_status(),
            subdl: self.subdl.to_status(),
        }
    }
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

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 8 {
        let last4: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{last4}")
    } else {
        "••••".to_string()
    }
}

/// Normalizes a language token (e.g. `"eng"`, `"English"`, `"ar-EG"`, `"pt_BR"`) into a canonical
/// lowercase code (`"en"`, `"ar"`, `"pt-br"`). Returns `Err` on invalid/control characters.
pub fn normalize_language_code(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 24 || trimmed.chars().any(|c| c.is_control()) {
        return Err(format!("Invalid subtitle language code '{trimmed}'"));
    }

    let lower = trimmed.to_ascii_lowercase().replace('_', "-");
    let mapped = match lower.as_str() {
        "en" | "eng" | "english" | "en-us" | "en-gb" => "en".to_string(),
        "ar" | "ara" | "arabic" | "ar-eg" | "ar-sa" => "ar".to_string(),
        "fr" | "fre" | "fra" | "french" | "fr-fr" | "fr-ca" => "fr".to_string(),
        "es" | "spa" | "spanish" | "es-es" | "es-la" | "es-mx" => "es".to_string(),
        "de" | "ger" | "deu" | "german" | "de-de" => "de".to_string(),
        "ja" | "jpn" | "japanese" | "ja-jp" => "ja".to_string(),
        "it" | "ita" | "italian" | "it-it" => "it".to_string(),
        "ru" | "rus" | "russian" | "ru-ru" => "ru".to_string(),
        "tr" | "tur" | "turkish" | "tr-tr" => "tr".to_string(),
        "ko" | "kor" | "korean" | "ko-kr" => "ko".to_string(),
        "hi" | "hin" | "hindi" | "hi-in" => "hi".to_string(),
        "nl" | "dut" | "nld" | "dutch" | "nl-nl" => "nl".to_string(),
        "pl" | "pol" | "polish" | "pl-pl" => "pl".to_string(),
        "sv" | "swe" | "swedish" => "sv".to_string(),
        "da" | "dan" | "danish" => "da".to_string(),
        "no" | "nor" | "norwegian" => "no".to_string(),
        "fi" | "fin" | "finnish" => "fi".to_string(),
        "cs" | "cze" | "ces" | "czech" => "cs".to_string(),
        "el" | "gre" | "ell" | "greek" => "el".to_string(),
        "he" | "heb" | "hebrew" => "he".to_string(),
        "fa" | "per" | "fas" | "persian" | "farsi" => "fa".to_string(),
        "id" | "ind" | "indonesian" => "id".to_string(),
        "vi" | "vie" | "vietnamese" => "vi".to_string(),
        "th" | "tha" | "thai" => "th".to_string(),
        "ro" | "rum" | "ron" | "romanian" => "ro".to_string(),
        "hu" | "hun" | "hungarian" => "hu".to_string(),
        "uk" | "ukr" | "ukrainian" => "uk".to_string(),
        "pt-br" | "pob" | "brazilian" | "br-pt" => "pt-br".to_string(),
        "pt" | "por" | "portuguese" | "pt-pt" => "pt".to_string(),
        "zh-tw" | "zht" | "zh-hant" => "zh-tw".to_string(),
        "zh" | "chi" | "zho" | "chinese" | "zh-cn" | "zhs" | "zh-hans" => "zh".to_string(),
        other => {
            if other.len() < 2
                || other.len() > 16
                || !other
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                || other.starts_with('-')
                || other.ends_with('-')
            {
                return Err(format!("Invalid subtitle language code '{trimmed}'"));
            }
            other.to_string()
        }
    };

    Ok(Some(mapped))
}

/// Parses and deduplicates a slice of raw language strings (supporting comma-separated tokens).
pub fn parse_language_list<S: AsRef<str>>(items: &[S]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for item in items {
        for part in item.as_ref().split(',') {
            if let Some(code) = normalize_language_code(part)? {
                if !out.iter().any(|existing| existing == &code) {
                    out.push(code);
                }
            }
        }
    }
    if out.len() > MAX_PREFERRED_LANGUAGES {
        return Err(format!(
            "Preferred languages cannot exceed {MAX_PREFERRED_LANGUAGES} entries"
        ));
    }
    Ok(out)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn validate_api_key(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() > 512
        || trimmed
            .chars()
            .any(|c| c == '\r' || c == '\n' || c == '\0' || c.is_control())
    {
        return Err(format!("Invalid characters in {label} API key"));
    }
    Ok(trimmed.to_string())
}

pub async fn load_subtitle_settings(
    repo: &SettingsRepository,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> StoredSubtitleSettings {
    let env_os = std::env::var(ENV_OPENSUBTITLES_API_KEY).ok();
    let env_sd = std::env::var(ENV_SUBDL_API_KEY).ok();
    load_subtitle_settings_with_env(
        repo,
        env_os.as_deref().or(fallback_os_key),
        env_sd.as_deref().or(fallback_subdl_key),
    )
    .await
}

pub async fn load_subtitle_settings_with_env(
    repo: &SettingsRepository,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> StoredSubtitleSettings {
    let mut out = StoredSubtitleSettings::default();
    let stored = match repo.get_all().await {
        Ok(map) => map,
        Err(e) => {
            tracing::warn!("Could not read stored subtitle settings, using defaults: {e}");
            std::collections::HashMap::new()
        }
    };

    if let Some(raw_langs) = stored.get(KEY_SUBTITLES_PREFERRED_LANGUAGES) {
        if let Ok(parsed) = parse_language_list(&[raw_langs.as_str()]) {
            if !parsed.is_empty() {
                out.preferred_languages = parsed;
            }
        }
    }

    if let Some(raw_hi) = stored.get(KEY_SUBTITLES_HEARING_IMPAIRED) {
        if let Some(hi) = HearingImpairedPreference::parse_stored(raw_hi) {
            out.hearing_impaired = hi;
        }
    }

    // OpenSubtitles key: DB row takes precedence (including explicit "" clear); else env/client fallback
    let os_key = match stored.get(KEY_OPENSUBTITLES_API_KEY) {
        Some(db_val) => db_val.trim().to_string(),
        None => fallback_os_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string(),
    };
    let os_enabled = stored
        .get(KEY_OPENSUBTITLES_ENABLED)
        .and_then(|s| parse_bool(s))
        .unwrap_or(!os_key.is_empty());
    out.opensubtitles = StoredProviderSettings {
        enabled: os_enabled,
        api_key: os_key,
    };

    // SubDL key: DB row takes precedence (including explicit "" clear); else env/client fallback
    let sd_key = match stored.get(KEY_SUBDL_API_KEY) {
        Some(db_val) => db_val.trim().to_string(),
        None => fallback_subdl_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string(),
    };
    let sd_enabled = stored
        .get(KEY_SUBDL_ENABLED)
        .and_then(|s| parse_bool(s))
        .unwrap_or(!sd_key.is_empty());
    out.subdl = StoredProviderSettings {
        enabled: sd_enabled,
        api_key: sd_key,
    };

    out
}

pub async fn update_subtitle_settings(
    repo: &SettingsRepository,
    update: SubtitleSettingsUpdate,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> Result<StoredSubtitleSettings, String> {
    let mut entries = Vec::new();

    if let Some(langs) = update.preferred_languages {
        let parsed = parse_language_list(&langs)?;
        let effective = if parsed.is_empty() {
            vec!["en".to_string()]
        } else {
            parsed
        };
        entries.push((
            KEY_SUBTITLES_PREFERRED_LANGUAGES.to_string(),
            effective.join(","),
        ));
    }

    if let Some(hi) = update.hearing_impaired {
        entries.push((
            KEY_SUBTITLES_HEARING_IMPAIRED.to_string(),
            hi.as_str().to_string(),
        ));
    }

    if let Some(raw_key) = update.opensubtitles_api_key {
        let clean = validate_api_key(&raw_key, "OpenSubtitles")?;
        // If user supplies a new non-empty key without explicitly setting opensubtitles_enabled,
        // auto-enable OpenSubtitles unless they explicitly sent opensubtitles_enabled: Some(false).
        if !clean.is_empty() && update.opensubtitles_enabled.is_none() {
            let current = load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await;
            if current.opensubtitles.api_key.is_empty() && !current.opensubtitles.enabled {
                entries.push((KEY_OPENSUBTITLES_ENABLED.to_string(), "true".to_string()));
            }
        }
        entries.push((KEY_OPENSUBTITLES_API_KEY.to_string(), clean));
    }

    if let Some(enabled) = update.opensubtitles_enabled {
        entries.push((KEY_OPENSUBTITLES_ENABLED.to_string(), enabled.to_string()));
    }

    if let Some(raw_key) = update.subdl_api_key {
        let clean = validate_api_key(&raw_key, "SubDL")?;
        if !clean.is_empty() && update.subdl_enabled.is_none() {
            let current = load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await;
            if current.subdl.api_key.is_empty() && !current.subdl.enabled {
                entries.push((KEY_SUBDL_ENABLED.to_string(), "true".to_string()));
            }
        }
        entries.push((KEY_SUBDL_API_KEY.to_string(), clean));
    }

    if let Some(enabled) = update.subdl_enabled {
        entries.push((KEY_SUBDL_ENABLED.to_string(), enabled.to_string()));
    }

    if !entries.is_empty() {
        repo.set_many(&entries)
            .await
            .map_err(|e| format!("Failed to persist subtitle settings: {e}"))?;
    }

    Ok(load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};

    #[test]
    fn test_language_normalization_and_masking() {
        let list = parse_language_list(&["English, ara", "PT_BR", "eng", "zh-CN"]).unwrap();
        assert_eq!(list, vec!["en", "ar", "pt-br", "zh"]);

        assert!(parse_language_list(&["en; DROP TABLE"]).is_err());
        assert_eq!(mask_api_key("abcdefgh1234"), "••••1234");
        assert_eq!(mask_api_key("short"), "••••");
    }

    #[tokio::test]
    async fn test_subtitle_settings_persistence_fallback_and_clear() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = SettingsRepository::new(pool);

        // 1. Env fallback activates provider when SQLite has no row yet
        let initial =
            load_subtitle_settings_with_env(&repo, Some("env-os-key-9988"), None).await;
        assert_eq!(initial.preferred_languages, vec!["en"]);
        assert!(initial.opensubtitles.is_active());
        assert_eq!(
            initial.to_response().opensubtitles.api_key_hint.as_deref(),
            Some("••••9988")
        );
        assert!(!initial.subdl.is_active());

        // 2. Saving SubDL key + languages + Prefer SDH persists and masks keys
        let updated = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                preferred_languages: Some(vec!["Arabic".into(), "en-US".into()]),
                hearing_impaired: Some(HearingImpairedPreference::Prefer),
                subdl_enabled: Some(true),
                subdl_api_key: Some("subdl-secret-7744".into()),
                ..Default::default()
            },
            Some("env-os-key-9988"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(updated.preferred_languages, vec!["ar", "en"]);
        assert_eq!(updated.hearing_impaired, HearingImpairedPreference::Prefer);
        assert!(updated.subdl.is_active());
        assert_eq!(
            updated.to_response().subdl.api_key_hint.as_deref(),
            Some("••••7744")
        );

        // 3. Clearing OpenSubtitles key with "" stores empty row that overrides env fallback
        let cleared = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                opensubtitles_api_key: Some(String::new()),
                ..Default::default()
            },
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!cleared.opensubtitles.is_active());
        let with_env_after_clear =
            load_subtitle_settings_with_env(&repo, Some("env-os-key-9988"), None).await;
        assert!(
            with_env_after_clear.opensubtitles.api_key.is_empty(),
            "Explicit empty DB key must override env fallback"
        );

        // 4. Reject control characters in API key
        let bad = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                subdl_api_key: Some("bad\nkey".into()),
                ..Default::default()
            },
            None,
            None,
        )
        .await;
        assert!(bad.is_err());
    }
}
```

- [ ] **Step 4: Export `settings` and `zip_extract` in `crates/kadr-server/src/subtitles/mod.rs` and run Cargo tests**

Update `crates/kadr-server/src/subtitles/mod.rs`:

```rust
pub mod opensubtitles;
pub mod service;
pub mod settings;
pub mod zip_extract;

pub use opensubtitles::{OpenSubtitlesClient, OpenSubtitlesError};
pub use service::{SubtitleDeliveryService, SubtitleServiceError, MAX_SUBTITLE_TEXT_BYTES};
pub use settings::{
    load_subtitle_settings, load_subtitle_settings_with_env, mask_api_key,
    normalize_language_code, parse_language_list, update_subtitle_settings,
    HearingImpairedPreference, ProviderSettingsStatus, StoredProviderSettings,
    StoredSubtitleSettings, SubtitleSettingsResponse, SubtitleSettingsUpdate,
};
pub use zip_extract::{
    detect_subtitle_format, extract_subtitle_payload, is_zip_bytes, ExtractedSubtitle,
    ZipExtractError,
};
```

Run:
```bash
cargo test -p kadr-core subtitles && cargo test -p kadr-server --lib subtitles
```
Expected: PASS (`kadr-core` subtitle tests + `zip_extract` and `settings` unit tests all green).

- [ ] **Step 5: Commit Task 1**

```bash
git add crates/kadr-core/src/subtitles.rs crates/kadr-server/src/subtitles/mod.rs crates/kadr-server/src/subtitles/zip_extract.rs crates/kadr-server/src/subtitles/settings.rs
git commit -m "feat(subtitles): add SubtitleProvider, pure-Rust ZIP extractor, and persisted settings"
```

---

### Task 2: Context-Rich `OpenSubtitlesClient` + `SubDLClient` & Release-Aware `OnlineSubtitleService` (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/subtitles/opensubtitles.rs`
- Create: `crates/kadr-server/src/subtitles/subdl.rs`
- Create: `crates/kadr-server/src/subtitles/online.rs`
- Modify: `crates/kadr-server/src/subtitles/mod.rs`

**Interfaces:**
- Consumes: Task 1 (`SubtitleProvider`, `OnlineSubtitleMatch`, `StoredSubtitleSettings`, `HearingImpairedPreference`, `load_subtitle_settings`, `parse_language_list`, `extract_subtitle_payload`, `ExtractedSubtitle`, `MAX_SUBTITLE_TEXT_BYTES`)
- Produces:
  - `kadr_server::subtitles::subdl::{SubDLClient, SubDLError, validate_subdl_path}`
  - `kadr_server::subtitles::online::{SubtitleSearchContext, OnlineSearchOutcome, DownloadedSubtitlePayload, OnlineSubtitleError, OnlineSubtitleService, rank_subtitle_matches, sanitize_download_stem}`
  - `OpenSubtitlesClient::api_key(&self) -> Option<&str>`, `search_with_context(...)`, `download_with_key(...)`

- [ ] **Step 1: Upgrade `crates/kadr-server/src/subtitles/opensubtitles.rs` for dynamic API keys, `SubtitleSearchContext`, `"os:<id>"` + bare `"<id>"` compatibility, and `16 MiB` bounded downloads**

Update `crates/kadr-server/src/subtitles/opensubtitles.rs`:
- Set `pub const USER_AGENT: &str = concat!("Kadr Media Server v", env!("CARGO_PKG_VERSION"));`.
- Add `pub fn api_key(&self) -> Option<&str> { self.api_key.as_deref() }` and `pub fn base_url(&self) -> &str { &self.base_url }`.
- Keep `pub async fn search(&self, query: &str, year: Option<u32>, languages: &[String]) -> Result<Vec<OnlineSubtitleMatch>, OpenSubtitlesError>` delegating to `search_with_context(None, &ctx, languages)` (keeping unprefixed `id` in legacy `search(...)` or using `"os:<id>"` in `search_with_context(...)` — specifically: have `search_with_context` emit `id: format!("os:{id}")` and `provider: SubtitleProvider::Opensubtitles`, while legacy `search(...)` keeps `id` unprefixed so any direct unit caller of `OpenSubtitlesClient::search` stays backward-compatible, AND `download_with_key` / `download` strip an optional `"os:"` prefix before parsing `u64`!).
- In `search_with_context(&self, api_key_override: Option<&str>, ctx: &SubtitleSearchContext, languages: &[String])`:
  - Resolve `effective_key = api_key_override.map(str::trim).filter(|s| !s.is_empty()).or(self.api_key.as_deref())`. If `None`, return `Ok(Vec::new())`.
  - Build `query_params`:
    - If `ctx.is_episode`:
      - `query_params.push(("type", "episode".to_string()))`;
      - If `let Some(s) = ctx.season { query_params.push(("season_number", s.to_string())); }`
      - If `let Some(ep) = ctx.episode { query_params.push(("episode_number", ep.to_string())); }`
      - Prefer `ctx.parent_imdb_id.as_deref().and_then(parse_numeric_imdb_id)` as `parent_imdb_id`, else `ctx.parent_tmdb_id` as `parent_tmdb_id`, else `ctx.imdb_id.as_deref().and_then(parse_numeric_imdb_id)` as `imdb_id`, else `ctx.tmdb_id` as `tmdb_id`; when no external ID is present, push `("query", ctx.query_title.clone())` (+ `year` if set).
    - Else (movie):
      - `query_params.push(("type", "movie".to_string()))`;
      - Prefer `ctx.imdb_id.as_deref().and_then(parse_numeric_imdb_id)` as `imdb_id`, else `ctx.tmdb_id` as `tmdb_id`, else `("query", ctx.query_title.clone())` (+ `year` if set).
    - Map `languages` to lowercase ISO codes joined with `,` (`"pt-br"`, `"zh-cn"` for `"zh"`, `"zh-tw"` for `"zh-tw"`, else the normalized code).
- In `download_with_key(&self, api_key_override: Option<&str>, file_id: &str)`:
  - Strip optional `"os:"` prefix: `let raw_id = file_id.strip_prefix("os:").unwrap_or(file_id);`.
  - Stream chunks from `file_resp` via `while let Some(chunk) = file_resp.chunk().await?` enforcing `MAX_SUBTITLE_TEXT_BYTES` (`16 MiB`), returning `OpenSubtitlesError::Parse("Downloaded subtitle exceeds 16 MiB limit".into())` if exceeded.

Helper for OpenSubtitles numeric IMDb IDs:
```rust
fn parse_numeric_imdb_id(raw: &str) -> Option<String> {
    let digits = raw.trim().trim_start_matches("tt").trim_start_matches('0');
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        Some(digits.to_string())
    } else {
        None
    }
}
```

- [ ] **Step 2: Create `crates/kadr-server/src/subtitles/subdl.rs` with SSRF-safe path validation and mock-server unit tests**

Create `crates/kadr-server/src/subtitles/subdl.rs`:

```rust
use std::path::Path;
use std::time::Duration;

use kadr_core::subtitles::{OnlineSubtitleMatch, SubtitleProvider};
use serde::Deserialize;

use crate::subtitles::online::SubtitleSearchContext;
use crate::subtitles::opensubtitles::USER_AGENT;
use crate::subtitles::settings::normalize_language_code;
use crate::subtitles::MAX_SUBTITLE_TEXT_BYTES;

pub const DEFAULT_API_BASE_URL: &str = "https://api.subdl.com/api/v1";
pub const DEFAULT_DOWNLOAD_BASE_URL: &str = "https://dl.subdl.com";
const DEFAULT_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, thiserror::Error)]
pub enum SubDLError {
    #[error("SubDL API key is not configured")]
    NotConfigured,
    #[error("Invalid SubDL file identifier: {0}")]
    InvalidFileId(String),
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("SubDL API returned error (status {status}): {message}")]
    Api { status: u16, message: String },
    #[error("Failed to parse SubDL response: {0}")]
    Parse(String),
    #[error("Downloaded SubDL archive exceeds 16 MiB limit")]
    TooLarge,
}

#[derive(Clone)]
pub struct SubDLClient {
    api_key: Option<String>,
    api_base_url: String,
    download_base_url: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for SubDLClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubDLClient")
            .field("is_configured", &self.api_key.is_some())
            .field("api_base_url", &self.api_base_url)
            .field("download_base_url", &self.download_base_url)
            .finish()
    }
}

/// Validates and normalizes a SubDL download path to `/subtitle/<safe_chars>`,
/// rejecting traversal (`..`), query strings, schemes, hosts, and non-subtitle paths.
pub fn validate_subdl_path(raw: &str) -> Result<String, SubDLError> {
    let trimmed = raw.trim();
    let without_prefix = trimmed.strip_prefix("sd:").unwrap_or(trimmed);

    // Strip trusted dl.subdl.com origin only when normalizing search responses;
    // any other scheme/host or `://` is rejected.
    let rel = if let Some(rest) = without_prefix.strip_prefix("https://dl.subdl.com/") {
        format!("/{rest}")
    } else if let Some(rest) = without_prefix.strip_prefix("http://dl.subdl.com/") {
        format!("/{rest}")
    } else if without_prefix.starts_with('/') {
        without_prefix.to_string()
    } else {
        format!("/{without_prefix}")
    };

    if !rel.starts_with("/subtitle/") || rel.len() <= "/subtitle/".len() || rel.len() > 256 {
        return Err(SubDLError::InvalidFileId(
            "Path must begin with /subtitle/".to_string(),
        ));
    }
    if rel.contains("..") || rel.contains("//") || rel.ends_with('/') {
        return Err(SubDLError::InvalidFileId(
            "Path contains disallowed traversal or empty segment".to_string(),
        ));
    }
    let tail = &rel["/subtitle/".len()..];
    if !tail
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err(SubDLError::InvalidFileId(
            "Path contains disallowed characters".to_string(),
        ));
    }

    Ok(rel)
}

fn to_subdl_language_code(norm_lang: &str) -> &'static str {
    match norm_lang {
        "en" => "EN",
        "ar" => "AR",
        "fr" => "FR",
        "es" => "ES",
        "de" => "DE",
        "ja" => "JA",
        "it" => "IT",
        "ru" => "RU",
        "tr" => "TR",
        "ko" => "KO",
        "hi" => "HI",
        "nl" => "NL",
        "pl" => "PL",
        "sv" => "SV",
        "da" => "DA",
        "no" => "NO",
        "fi" => "FI",
        "cs" => "CS",
        "el" => "EL",
        "he" => "HE",
        "fa" => "FA",
        "id" => "ID",
        "vi" => "VI",
        "th" => "TH",
        "ro" => "RO",
        "hu" => "HU",
        "uk" => "UK",
        "pt-br" => "BR_PT",
        "pt" => "PT",
        "zh-tw" => "ZH_BG",
        "zh" => "ZH",
        _ => "EN",
    }
}

fn from_subdl_language(raw: Option<&str>, fallback_name: Option<&str>) -> String {
    for candidate in [raw, fallback_name].into_iter().flatten() {
        let upper = candidate.trim().to_ascii_uppercase();
        if upper == "BR_PT" {
            return "pt-br".to_string();
        }
        if upper == "ZH_BG" {
            return "zh-tw".to_string();
        }
        if let Ok(Some(code)) = normalize_language_code(candidate) {
            return code;
        }
    }
    "en".to_string()
}

fn parse_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolOrInt {
        Bool(bool),
        Int(i64),
        Str(String),
    }
    match Option::<BoolOrInt>::deserialize(deserializer)? {
        Some(BoolOrInt::Bool(b)) => Ok(b),
        Some(BoolOrInt::Int(n)) => Ok(n != 0),
        Some(BoolOrInt::Str(s)) => Ok(matches!(s.trim(), "1" | "true" | "TRUE")),
        None => Ok(false),
    }
}

#[derive(Debug, Deserialize)]
struct SubDLSearchResponse {
    #[serde(default)]
    status: Option<bool>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    subtitles: Vec<SubDLSubtitleItem>,
}

#[derive(Debug, Deserialize)]
struct SubDLSubtitleItem {
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    sub_dl_link: Option<String>,
    #[serde(default, deserialize_with = "parse_bool_or_int")]
    hi: bool,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    rating: Option<f32>,
    #[serde(default)]
    download_count: Option<u32>,
    #[serde(default)]
    unpack_files: Vec<SubDLUnpackFile>,
}

#[derive(Debug, Deserialize)]
struct SubDLUnpackFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default, deserialize_with = "parse_bool_or_int")]
    hi: bool,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

impl SubDLClient {
    pub fn new(
        api_key: Option<String>,
        api_base_url: Option<String>,
        download_base_url: Option<String>,
    ) -> Self {
        let api_key = api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        let api_base_url = api_base_url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE_URL.to_string());
        let download_base_url = download_base_url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| DEFAULT_DOWNLOAD_BASE_URL.to_string());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .build()
            .unwrap_or_default();

        Self {
            api_key,
            api_base_url,
            download_base_url,
            client,
        }
    }

    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    fn normalize_response_url(&self, raw_url: &str) -> Result<String, SubDLError> {
        let trimmed = raw_url.trim();
        let stripped = if let Some(rest) = trimmed.strip_prefix(&self.download_base_url) {
            rest
        } else {
            trimmed
        };
        validate_subdl_path(stripped)
    }

    pub async fn search_with_context(
        &self,
        api_key_override: Option<&str>,
        ctx: &SubtitleSearchContext,
        languages: &[String],
    ) -> Result<Vec<OnlineSubtitleMatch>, SubDLError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref());
        let Some(api_key) = effective_key else {
            return Ok(Vec::new());
        };

        let url = format!("{}/subtitles", self.api_base_url);
        let mut params: Vec<(&str, String)> = Vec::new();
        params.push(("api_key", api_key.to_string()));
        params.push(("subs_per_page", "30".to_string()));
        params.push(("unpack", "1".to_string()));
        params.push((
            "type",
            if ctx.is_episode { "tv" } else { "movie" }.to_string(),
        ));

        if !languages.is_empty() {
            let mut codes = Vec::new();
            for lang in languages {
                let code = to_subdl_language_code(lang);
                if !codes.contains(&code) {
                    codes.push(code);
                }
            }
            params.push(("languages", codes.join(",")));
        }

        if ctx.is_episode {
            if let Some(ref imdb) = ctx.parent_imdb_id.as_ref().or(ctx.imdb_id.as_ref()) {
                params.push(("imdb_id", imdb.clone()));
            } else if let Some(tmdb) = ctx.parent_tmdb_id.or(ctx.tmdb_id) {
                params.push(("tmdb_id", tmdb.to_string()));
            } else {
                params.push(("film_name", ctx.query_title.clone()));
                if let Some(y) = ctx.year {
                    params.push(("year", y.to_string()));
                }
            }
            if let Some(s) = ctx.season {
                params.push(("season_number", s.to_string()));
            }
            if let Some(ep) = ctx.episode {
                params.push(("episode_number", ep.to_string()));
            }
        } else if let Some(ref imdb) = ctx.imdb_id {
            params.push(("imdb_id", imdb.clone()));
        } else if let Some(tmdb) = ctx.tmdb_id {
            params.push(("tmdb_id", tmdb.to_string()));
        } else {
            params.push(("film_name", ctx.query_title.clone()));
            if let Some(y) = ctx.year {
                params.push(("year", y.to_string()));
            }
        }

        tracing::info!(
            title = %ctx.query_title,
            is_episode = ctx.is_episode,
            languages = ?languages,
            url = %url,
            "Searching SubDL subtitles (api_key parameter omitted)"
        );

        let resp = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .query(&params)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(SubDLError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let parsed: SubDLSearchResponse = resp
            .json()
            .await
            .map_err(|e| SubDLError::Parse(format!("Invalid SubDL JSON: {e}")))?;

        if parsed.status == Some(false) {
            let err_msg = parsed
                .error
                .or(parsed.message)
                .unwrap_or_else(|| "SubDL returned status=false".to_string());
            let lower = err_msg.to_ascii_lowercase();
            if lower.contains("can't find")
                || lower.contains("cannot find")
                || lower.contains("not found")
                || lower.contains("no subtitle")
            {
                return Ok(Vec::new());
            }
            return Err(SubDLError::Api {
                status: 400,
                message: err_msg,
            });
        }

        let mut matches = Vec::new();
        for item in parsed.subtitles {
            let base_lang = from_subdl_language(item.lang.as_deref(), item.language.as_deref());
            if !item.unpack_files.is_empty() {
                for uf in item.unpack_files {
                    if ctx.is_episode {
                        if let (Some(ts), Some(fs)) = (ctx.season, uf.season.or(item.season)) {
                            if fs > 0 && fs != ts {
                                continue;
                            }
                        }
                        if let (Some(te), Some(fe)) = (ctx.episode, uf.episode.or(item.episode)) {
                            if fe > 0 && fe != te {
                                continue;
                            }
                        }
                    }
                    let Some(raw_url) = uf.url.as_deref() else {
                        continue;
                    };
                    let Ok(sub_path) = self.normalize_response_url(raw_url) else {
                        continue;
                    };
                    let format = uf
                        .format
                        .or_else(|| {
                            uf.name.as_deref().and_then(|n| {
                                Path::new(n)
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .map(|s| s.to_ascii_lowercase())
                            })
                        })
                        .unwrap_or_else(|| "srt".to_string());
                    let lang = if uf.language.is_some() {
                        from_subdl_language(uf.language.as_deref(), Some(&base_lang))
                    } else {
                        base_lang.clone()
                    };
                    matches.push(OnlineSubtitleMatch {
                        id: format!("sd:{sub_path}"),
                        provider: SubtitleProvider::Subdl,
                        language: lang,
                        release_name: uf
                            .name
                            .or(uf.release_name)
                            .or_else(|| item.release_name.clone())
                            .or_else(|| item.name.clone()),
                        hearing_impaired: uf.hi || item.hi,
                        format,
                        download_count: item.download_count.unwrap_or(0),
                        rating: item.rating,
                    });
                }
            } else {
                if ctx.is_episode {
                    if let (Some(ts), Some(is)) = (ctx.season, item.season) {
                        if is > 0 && is != ts {
                            continue;
                        }
                    }
                    if let (Some(te), Some(ie)) = (ctx.episode, item.episode) {
                        if ie > 0 && ie != te {
                            continue;
                        }
                    }
                }
                let Some(raw_url) = item.url.as_deref().or(item.sub_dl_link.as_deref()) else {
                    continue;
                };
                let Ok(sub_path) = self.normalize_response_url(raw_url) else {
                    continue;
                };
                matches.push(OnlineSubtitleMatch {
                    id: format!("sd:{sub_path}"),
                    provider: SubtitleProvider::Subdl,
                    language: base_lang,
                    release_name: item.release_name.or(item.name),
                    hearing_impaired: item.hi,
                    format: "srt".to_string(),
                    download_count: item.download_count.unwrap_or(0),
                    rating: item.rating,
                });
            }
        }

        Ok(matches)
    }

    pub async fn download_with_key(
        &self,
        api_key_override: Option<&str>,
        file_id: &str,
    ) -> Result<(Vec<u8>, String), SubDLError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref())
            .ok_or(SubDLError::NotConfigured)?;

        let validated_path = validate_subdl_path(file_id)?;
        let download_url = format!("{}{}", self.download_base_url, validated_path);

        tracing::info!(
            path = %validated_path,
            "Downloading SubDL subtitle archive/file (x-api-key header omitted)"
        );

        let mut resp = self
            .client
            .get(&download_url)
            .header("User-Agent", USER_AGENT)
            .header("x-api-key", effective_key)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(SubDLError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if (bytes.len() + chunk.len()) as u64 > MAX_SUBTITLE_TEXT_BYTES {
                return Err(SubDLError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }

        let file_name = Path::new(&validated_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("subtitle.zip")
            .to_string();

        Ok((bytes, file_name))
    }
}
```

Include unit tests at the bottom of `subdl.rs` covering:
1. `validate_subdl_path` accepting `"sd:/subtitle/3197651-3213944.zip"` and `"https://dl.subdl.com/subtitle/3197651/410101"` while rejecting `"sd:https://evil.example/sub.zip"`, `"sd:/subtitle/../../etc/passwd"`, `"sd:/other/123.zip"`, and `"sd:/subtitle/123.zip?api_key=leak"`.
2. Mock Axum server test verifying `search_with_context` passes `imdb_id`, `languages=EN,AR`, `unpack=1`, handles `status: false, error: "can't find movie or tv"` as `Ok(vec![])`, and `download_with_key` sends `x-api-key` and downloads `/subtitle/...`.

- [ ] **Step 3: Create `crates/kadr-server/src/subtitles/online.rs` (`SubtitleSearchContext`, `OnlineSubtitleService`, concurrent fan-out, release-aware ranking, and download extraction)**

Create `crates/kadr-server/src/subtitles/online.rs`:

```rust
use std::sync::Arc;

use kadr_core::models::{MediaItem, MediaType};
use kadr_core::subtitles::{OnlineSubtitleMatch, SubtitleFormat, SubtitleProvider};
use kadr_storage::repos::{MediaItemRepository, SettingsRepository};

use crate::subtitles::opensubtitles::{OpenSubtitlesClient, OpenSubtitlesError};
use crate::subtitles::settings::{
    load_subtitle_settings, parse_language_list, update_subtitle_settings,
    HearingImpairedPreference, StoredSubtitleSettings, SubtitleSettingsUpdate,
};
use crate::subtitles::subdl::{SubDLClient, SubDLError};
use crate::subtitles::zip_extract::{extract_subtitle_payload, ZipExtractError};

const MAX_RANKED_RESULTS: usize = 60;

#[derive(Debug, Clone, Default)]
pub struct SubtitleSearchContext {
    pub query_title: String,
    pub episode_title: Option<String>,
    pub year: Option<u32>,
    pub is_episode: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub imdb_id: Option<String>,
    pub parent_imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub parent_tmdb_id: Option<i64>,
    pub file_name: String,
    pub release_group: Option<String>,
    pub resolution_height: Option<u32>,
    pub video_codec: Option<String>,
}

impl SubtitleSearchContext {
    pub async fn from_item(item: &MediaItem, media_repo: &MediaItemRepository) -> Self {
        let is_episode = item.item_type == MediaType::Episode
            || (item.metadata.season.is_some() && item.metadata.episode.is_some());
        let item_imdb = item
            .metadata
            .extra
            .get("imdb_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let item_tmdb = item.metadata.extra.get("tmdb_id").and_then(|v| v.as_i64());

        let mut parent_imdb_id = None;
        let mut parent_tmdb_id = None;
        let mut show_year = None;

        let series_title = item
            .metadata
            .series_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if is_episode {
            if let Some(st) = series_title {
                if let Ok(Some(show)) = media_repo.find_show_by_title(&item.library_id, st).await {
                    parent_imdb_id = show
                        .metadata
                        .extra
                        .get("imdb_id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    parent_tmdb_id = show.metadata.extra.get("tmdb_id").and_then(|v| v.as_i64());
                    show_year = show.release_year.and_then(|y| u32::try_from(y).ok());
                }
            }
        }

        let query_title = if is_episode {
            series_title.unwrap_or(item.title.as_str()).to_string()
        } else {
            item.title.clone()
        };

        Self {
            query_title,
            episode_title: if is_episode {
                Some(item.title.clone())
            } else {
                None
            },
            year: item
                .release_year
                .and_then(|y| u32::try_from(y).ok())
                .or(show_year),
            is_episode,
            season: item.metadata.season,
            episode: item.metadata.episode,
            imdb_id: item_imdb,
            parent_imdb_id,
            tmdb_id: item_tmdb,
            parent_tmdb_id,
            file_name: item.file_name.clone(),
            release_group: item.metadata.release_group.clone(),
            resolution_height: item.technical.height(),
            video_codec: item.technical.video_codec.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OnlineSearchOutcome {
    pub configured: bool,
    pub preferred_languages: Vec<String>,
    pub providers: Vec<SubtitleProvider>,
    pub matches: Vec<OnlineSubtitleMatch>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadedSubtitlePayload {
    pub provider: SubtitleProvider,
    pub bytes: Vec<u8>,
    pub format: SubtitleFormat,
    pub extension: &'static str,
    pub safe_file_stem: String,
}

#[derive(Debug, thiserror::Error)]
pub enum OnlineSubtitleError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Upstream(String),
}

#[derive(Clone)]
pub struct OnlineSubtitleService {
    settings_repo: SettingsRepository,
    opensubtitles: Arc<OpenSubtitlesClient>,
    subdl: Arc<SubDLClient>,
}

impl OnlineSubtitleService {
    pub fn new(
        settings_repo: SettingsRepository,
        opensubtitles: Arc<OpenSubtitlesClient>,
        subdl: Arc<SubDLClient>,
    ) -> Self {
        Self {
            settings_repo,
            opensubtitles,
            subdl,
        }
    }

    pub async fn load_settings(&self) -> StoredSubtitleSettings {
        load_subtitle_settings(
            &self.settings_repo,
            self.opensubtitles.api_key(),
            self.subdl.api_key(),
        )
        .await
    }

    pub async fn update_settings(
        &self,
        update: SubtitleSettingsUpdate,
    ) -> Result<StoredSubtitleSettings, String> {
        update_subtitle_settings(
            &self.settings_repo,
            update,
            self.opensubtitles.api_key(),
            self.subdl.api_key(),
        )
        .await
    }

    pub async fn search_for_item(
        &self,
        item: &MediaItem,
        media_repo: &MediaItemRepository,
        raw_languages: Option<&str>,
    ) -> Result<OnlineSearchOutcome, OnlineSubtitleError> {
        let settings = self.load_settings().await;
        let requested_langs = match raw_languages.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => parse_language_list(&[raw])
                .map_err(OnlineSubtitleError::BadRequest)
                .map(|v| {
                    if v.is_empty() {
                        settings.preferred_languages.clone()
                    } else {
                        v
                    }
                })?,
            None => settings.preferred_languages.clone(),
        };

        let os_active = settings.opensubtitles.is_active();
        let sd_active = settings.subdl.is_active();

        if !os_active && !sd_active {
            return Ok(OnlineSearchOutcome {
                configured: false,
                preferred_languages: settings.preferred_languages,
                providers: Vec::new(),
                matches: Vec::new(),
                warnings: Vec::new(),
            });
        }

        let ctx = SubtitleSearchContext::from_item(item, media_repo).await;
        let mut providers = Vec::new();
        if os_active {
            providers.push(SubtitleProvider::Opensubtitles);
        }
        if sd_active {
            providers.push(SubtitleProvider::Subdl);
        }

        let os_fut = async {
            if os_active {
                Some(
                    self.opensubtitles
                        .search_with_context(
                            Some(&settings.opensubtitles.api_key),
                            &ctx,
                            &requested_langs,
                        )
                        .await,
                )
            } else {
                None
            }
        };

        let sd_fut = async {
            if sd_active {
                Some(
                    self.subdl
                        .search_with_context(
                            Some(&settings.subdl.api_key),
                            &ctx,
                            &requested_langs,
                        )
                        .await,
                )
            } else {
                None
            }
        };

        let (os_res, sd_res) = tokio::join!(os_fut, sd_fut);

        let mut raw_matches = Vec::new();
        let mut warnings = Vec::new();
        let mut successes = 0usize;
        let mut errors = Vec::new();

        if let Some(res) = os_res {
            match res {
                Ok(list) => {
                    successes += 1;
                    raw_matches.extend(list);
                }
                Err(e) => {
                    tracing::warn!("OpenSubtitles search failed: {e}");
                    let msg = format!("OpenSubtitles search failed: {e}");
                    warnings.push(msg.clone());
                    errors.push(msg);
                }
            }
        }

        if let Some(res) = sd_res {
            match res {
                Ok(list) => {
                    successes += 1;
                    raw_matches.extend(list);
                }
                Err(e) => {
                    tracing::warn!("SubDL search failed: {e}");
                    let msg = format!("SubDL search failed: {e}");
                    warnings.push(msg.clone());
                    errors.push(msg);
                }
            }
        }

        if successes == 0 {
            return Err(OnlineSubtitleError::Upstream(errors.join("; ")));
        }

        let ranked = rank_subtitle_matches(
            raw_matches,
            &ctx,
            settings.hearing_impaired,
            &requested_langs,
        );

        Ok(OnlineSearchOutcome {
            configured: true,
            preferred_languages: settings.preferred_languages,
            providers,
            matches: ranked,
            warnings,
        })
    }

    pub async fn download_for_item(
        &self,
        item: &MediaItem,
        media_repo: &MediaItemRepository,
        file_id: &str,
    ) -> Result<DownloadedSubtitlePayload, OnlineSubtitleError> {
        let trimmed_id = file_id.trim();
        if trimmed_id.is_empty() {
            return Err(OnlineSubtitleError::BadRequest(
                "file_id cannot be empty".to_string(),
            ));
        }

        let settings = self.load_settings().await;
        let ctx = SubtitleSearchContext::from_item(item, media_repo).await;

        let (provider, raw_bytes, upstream_name) = if trimmed_id.starts_with("sd:") {
            if !settings.subdl.is_active() {
                return Err(OnlineSubtitleError::BadRequest(
                    "SubDL integration is not configured".to_string(),
                ));
            }
            let (bytes, fname) = self
                .subdl
                .download_with_key(Some(&settings.subdl.api_key), trimmed_id)
                .await
                .map_err(|e| match e {
                    SubDLError::NotConfigured => OnlineSubtitleError::BadRequest(
                        "SubDL integration is not configured".to_string(),
                    ),
                    SubDLError::InvalidFileId(msg) => OnlineSubtitleError::BadRequest(msg),
                    other => {
                        OnlineSubtitleError::Upstream(format!("Failed to download subtitle: {other}"))
                    }
                })?;
            (SubtitleProvider::Subdl, bytes, fname)
        } else if trimmed_id.starts_with("os:")
            || trimmed_id.chars().all(|c| c.is_ascii_digit())
        {
            if !settings.opensubtitles.is_active() {
                return Err(OnlineSubtitleError::BadRequest(
                    "OpenSubtitles integration is not configured".to_string(),
                ));
            }
            let (bytes, fname) = self
                .opensubtitles
                .download_with_key(Some(&settings.opensubtitles.api_key), trimmed_id)
                .await
                .map_err(|e| match e {
                    OpenSubtitlesError::NotConfigured => OnlineSubtitleError::BadRequest(
                        "OpenSubtitles integration is not configured".to_string(),
                    ),
                    other => {
                        OnlineSubtitleError::Upstream(format!("Failed to download subtitle: {other}"))
                    }
                })?;
            (SubtitleProvider::Opensubtitles, bytes, fname)
        } else {
            return Err(OnlineSubtitleError::BadRequest(format!(
                "Unrecognized subtitle file_id '{trimmed_id}'"
            )));
        };

        let extracted = extract_subtitle_payload(
            &raw_bytes,
            &upstream_name,
            ctx.season,
            ctx.episode,
            &ctx.file_name,
        )
        .map_err(|e| match e {
            ZipExtractError::EmptyPayload | ZipExtractError::NoSubtitleFound => {
                OnlineSubtitleError::Upstream(e.to_string())
            }
            ZipExtractError::TooLarge => OnlineSubtitleError::Upstream(e.to_string()),
            other => OnlineSubtitleError::Upstream(other.to_string()),
        })?;

        Ok(DownloadedSubtitlePayload {
            provider,
            bytes: extracted.bytes,
            format: extracted.format,
            extension: extracted.extension,
            safe_file_stem: sanitize_download_stem(trimmed_id),
        })
    }
}

pub fn sanitize_download_stem(file_id: &str) -> String {
    let trimmed = file_id.trim();
    // Preserve legacy bare numeric IDs (e.g. "777" -> "777") so existing path expectations stay intact
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return trimmed.to_string();
    }
    if let Some(os_id) = trimmed.strip_prefix("os:") {
        if !os_id.is_empty() && os_id.chars().all(|c| c.is_ascii_digit()) {
            return format!("os_{os_id}");
        }
    }
    let raw = trimmed
        .strip_prefix("sd:/subtitle/")
        .or_else(|| trimmed.strip_prefix("sd:subtitle/"))
        .or_else(|| trimmed.strip_prefix("sd:"))
        .unwrap_or(trimmed);
    let raw_no_zip = raw.strip_suffix(".zip").unwrap_or(raw);
    let mut clean = String::from("sd_");
    for ch in raw_no_zip.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            clean.push(ch);
        } else if ch == '/' || ch == '.' {
            clean.push('_');
        }
        if clean.len() >= 96 {
            break;
        }
    }
    if clean == "sd_" {
        "sd_subtitle".to_string()
    } else {
        clean
    }
}
```

Implement `rank_subtitle_matches` in `online.rs` using the exact scoring weights from Spec Section 2.5 (stem match `+100`, release_group `+45`, resolution `+20`, source `+15`, codec `+12`, shared tokens `+4` up to `+28`, episode `SxxExx` `+30`, `HearingImpairedPreference::Prefer` `+15`, preferred language priority `+(12 - idx*2)`, popularity `(download_count + 1).log10() * 3.0` + `rating`, filtering `Exclude` SDH, sorting descending and truncating to `MAX_RANKED_RESULTS = 60`), plus unit tests verifying ranking order, SDH `Exclude`/`Prefer`, and partial-failure resilience when OpenSubtitles returns `429` while SubDL succeeds.

- [ ] **Step 4: Export `online` and `subdl` in `crates/kadr-server/src/subtitles/mod.rs` and run Cargo tests**

Update `crates/kadr-server/src/subtitles/mod.rs` to export `online` and `subdl` types, then run:
```bash
cargo test -p kadr-server --lib subtitles
```
Expected: PASS (all unit tests across `opensubtitles`, `subdl`, `online`, `settings`, `zip_extract`, and `service` green).

- [ ] **Step 5: Commit Task 2**

```bash
git add crates/kadr-server/src/subtitles/
git commit -m "feat(subtitles): add SubDL client and release-aware multi-provider orchestrator"
```

---

### Task 3: Admin Subtitle Settings Routes, Multi-Provider Search/Download Wiring & E2E Tests (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/api/subtitle_routes.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Modify: `crates/kadr-server/tests/subtitle_routes_test.rs`
- Modify: `tests/e2e_subtitles_test.rs`

**Interfaces:**
- Consumes: Task 1 & Task 2 (`OnlineSubtitleService`, `OnlineSubtitleError`, `SubtitleSettingsResponse`, `SubtitleSettingsUpdate`, `SubtitleProvider`)
- Produces:
  - `GET /api/v1/admin/settings/subtitles` (`RequireAdmin`) $\to$ `200 OK` `SubtitleSettingsResponse`
  - `PUT /api/v1/admin/settings/subtitles` (`RequireAdmin`) $\to$ `200 OK` `SubtitleSettingsResponse` (`400 INVALID_SETTINGS` on invalid input)
  - `GET /api/v1/subtitles/{item_id}/search` $\to$ `OnlineSubtitleSearchResponse { configured, preferred_languages, providers, matches, warnings }`
  - `POST /api/v1/subtitles/{item_id}/download` $\to$ routes `"os:<id>"`, bare `"<id>"`, and `"sd:/subtitle/..."`, writes UTF-8 `.{srt|ass|vtt}` file, and creates `SubtitleTrack` with accurate `SubtitleFormat`

- [ ] **Step 1: Wire `OnlineSubtitleService` in `crates/kadr-server/src/api/mod.rs` and `crates/kadr-server/src/api/subtitle_routes.rs`**

1. In `crates/kadr-server/src/api/subtitle_routes.rs`:
   - Extend `OnlineSubtitleSearchResponse`:
     ```rust
     #[derive(Debug, Clone, Serialize, Deserialize)]
     pub struct OnlineSubtitleSearchResponse {
         pub configured: bool,
         #[serde(default)]
         pub preferred_languages: Vec<String>,
         #[serde(default)]
         pub providers: Vec<SubtitleProvider>,
         pub matches: Vec<OnlineSubtitleMatch>,
         #[serde(default)]
         pub warnings: Vec<String>,
     }
     ```
   - Add `get_subtitle_settings` and `put_subtitle_settings` handlers guarded by `RequireAdmin`:
     ```rust
     /// `GET /api/v1/admin/settings/subtitles`
     pub async fn get_subtitle_settings(
         _admin: RequireAdmin,
         Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
     ) -> Json<SubtitleSettingsResponse> {
         let settings = online_subtitles.load_settings().await;
         Json(settings.to_response())
     }

     /// `PUT /api/v1/admin/settings/subtitles`
     pub async fn put_subtitle_settings(
         _admin: RequireAdmin,
         Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
         Json(update): Json<SubtitleSettingsUpdate>,
     ) -> Result<Json<SubtitleSettingsResponse>, (StatusCode, Json<serde_json::Value>)> {
         let updated = online_subtitles
             .update_settings(update)
             .await
             .map_err(|msg| {
                 (
                     StatusCode::BAD_REQUEST,
                     Json(serde_json::json!({
                         "error": "INVALID_SETTINGS",
                         "message": msg,
                     })),
                 )
             })?;
         Ok(Json(updated.to_response()))
     }
     ```
   - Update `search_online_subtitles` to extract `Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>` and call `online_subtitles.search_for_item(&item, &media_repo, query.languages.as_deref()).await`, mapping `OnlineSubtitleError::BadRequest` $\to$ `400` and `OnlineSubtitleError::Upstream` $\to$ `502 BAD_GATEWAY`.
   - Update `download_subtitle` to extract `Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>` and call `online_subtitles.download_for_item(&item, &media_repo, &body.file_id).await`:
     - Map `OnlineSubtitleError::BadRequest(msg)` $\to$ `(StatusCode::BAD_REQUEST, Json(json!({ "error": msg })))` (preserving `"OpenSubtitles integration is not configured"` for unconfigured OpenSubtitles requests!).
     - Map `OnlineSubtitleError::Upstream(msg)` $\to$ `(StatusCode::BAD_GATEWAY, Json(json!({ "error": msg })))`.
     - Save normalized UTF-8 bytes to `item_subtitles_dir.join(format!("{}.{}", payload.safe_file_stem, payload.extension))` and store `format: payload.format` on `SubtitleTrack`.
2. In `crates/kadr-server/src/api/mod.rs`:
   - In `create_router_with_ingest`, construct:
     ```rust
     let subdl_client = Arc::new(crate::subtitles::SubDLClient::new(None, None, None));
     let default_online_subtitles = Arc::new(crate::subtitles::OnlineSubtitleService::new(
         settings_repo.clone(),
         opensubtitles_client.clone(),
         subdl_client,
     ));
     ```
   - Mount `.route("/api/v1/admin/settings/subtitles", get(subtitle_routes::get_subtitle_settings).put(subtitle_routes::put_subtitle_settings))` on the router.
   - Insert `default_online_subtitles` in the fallback extensions middleware (`if req.extensions().get::<Arc<crate::subtitles::OnlineSubtitleService>>().is_none() { req.extensions_mut().insert(default_online_subtitles); }`) so tests can optionally override `Extension(Arc<OnlineSubtitleService>)` with a mock `SubDLClient` base URL while default callers automatically get the wired `OnlineSubtitleService`!

- [ ] **Step 2: Update & expand integration and E2E tests in `crates/kadr-server/tests/subtitle_routes_test.rs` and `tests/e2e_subtitles_test.rs`**

1. In `crates/kadr-server/tests/subtitle_routes_test.rs`:
   - Update line `481` assertion (`assert_eq!(matches[0]["id"], "os:98765")` and `assert_eq!(matches[0]["provider"], "opensubtitles")`), verify downloading with `"os:98765"` writes `os_98765.srt` AND keep a test verifying legacy bare `"98765"` still downloads to `98765.srt`.
   - Add `test_admin_subtitle_settings_rbac_and_hot_reload_dual_providers`:
     - Standard user calling `GET` or `PUT /api/v1/admin/settings/subtitles` receives `403 Forbidden`.
     - Admin `GET` returns default `preferred_languages: ["en"]`, `opensubtitles.api_key_configured: false`, `subdl.api_key_configured: false`.
     - Admin `PUT` configures both OpenSubtitles and SubDL API keys + `preferred_languages: ["ar", "en"]`, verifies masked hints (`••••...`) and that raw keys do NOT appear anywhere in the JSON body.
2. In `tests/e2e_subtitles_test.rs`:
   - Add `test_e2e_subdl_zip_arabic_cp1256_download_and_dual_provider_search`:
     - Spins up mock OpenSubtitles + mock SubDL Axum servers (`SubDL` returning a Deflate-compressed `.zip` containing a `Windows-1256` Arabic `.srt`).
     - Configures keys live via `PUT /api/v1/admin/settings/subtitles` (with zero startup API keys).
     - Calls `GET /api/v1/subtitles/{item_id}/search` (without `?languages=`, verifying server uses stored `preferred_languages`) and asserts merged ranked results contain both `"opensubtitles"` and `"subdl"` matches.
     - Calls `POST /api/v1/subtitles/{item_id}/download` with the SubDL `"sd:/subtitle/..."` match ID, verifies the `.zip` is unpacked and normalized to valid UTF-8 on disk, and verifies `GET /api/v1/subtitles/{id}/stream.vtt` serves clean Arabic UTF-8 WebVTT with zero `U+FFFD`.

- [ ] **Step 3: Run full Rust test suite for `kadr-server`**

Run:
```bash
cargo test -p kadr-server --test subtitle_routes_test --test e2e_subtitles_test
```
Expected: PASS (all existing and new subtitle route + E2E tests green).

- [ ] **Step 4: Commit Task 3**

```bash
git add crates/kadr-server/src/api/subtitle_routes.rs crates/kadr-server/src/api/mod.rs crates/kadr-server/tests/subtitle_routes_test.rs tests/e2e_subtitles_test.rs
git commit -m "feat(api): add admin subtitle settings endpoints and wire multi-provider search/download"
```

---

### Task 4: Frontend Admin `Subtitles` Tab, Upgraded Player/Modal Search & Delete UX, and Documentation (`web/` & `docs/`)

**Files:**
- Modify: `web/src/types/index.ts:341-383`
- Modify: `web/src/api/client.ts:769-801`
- Modify: `web/src/api/client.test.ts`
- Create: `web/src/components/admin/SubtitleSettingsPanel.tsx`
- Create: `web/src/components/admin/SubtitleSettingsPanel.test.tsx`
- Modify: `web/src/components/admin/AdminDashboard.tsx`
- Modify: `web/src/components/admin/AdminDashboard.test.tsx`
- Modify: `web/src/components/player/PlayerControls.tsx`
- Modify: `web/src/components/player/PlayerControls.test.tsx`
- Modify: `web/src/components/player/CinemaPlayer.tsx`
- Modify: `web/src/components/player/CinemaPlayer.test.tsx`
- Modify: `web/src/components/browse/ItemDetailsModal.tsx`
- Modify: `web/src/components/browse/BrowseScreen.test.tsx`
- Modify: `README.md`, `docs/CLIENT_GUIDE.md`, `packaging/systemd/kadr.env.example`

**Interfaces:**
- Consumes: Task 3 HTTP API (`GET`/`PUT /api/v1/admin/settings/subtitles`, extended `OnlineSubtitleSearchResponse`, `DELETE /api/v1/subtitles/{id}`)
- Produces:
  - `api.getSubtitleSettings()` & `api.updateSubtitleSettings(payload)`
  - `<SubtitleSettingsPanel />` mounted under `AdminDashboard` tab `'subtitles'` (`Subtitles`)
  - Provider-neutral search copy (`Search Subtitles Online`), server-default preferred language search when input is blank, `configured === false` guidance card, `OpenSubtitles` / `SubDL` + `SDH` result badges, and downloaded-track deletion in `ItemDetailsModal`.

- [ ] **Step 1: Extend TypeScript types & `KadrApiClient` + unit test in `web/src/api/client.test.ts`**

1. In `web/src/types/index.ts`, update the `// Subtitles` block:
   ```ts
   export type SubtitleSource = 'sidecar' | 'embedded' | 'downloaded';
   export type SubtitleFormat = 'srt' | 'vtt' | 'ass' | 'sub' | 'unknown';
   export type SubtitleProvider = 'opensubtitles' | 'subdl';
   export type HearingImpairedPreference = 'include' | 'prefer' | 'exclude';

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
   And add `provider?: SubtitleProvider;` to `SubtitleSearchResult` and `preferred_languages?: string[]; providers?: SubtitleProvider[]; warnings?: string[];` to `OnlineSubtitleSearchResponse`.
2. In `web/src/api/client.ts`:
   ```ts
   public async getSubtitleSettings(): Promise<SubtitleSettings> {
     return this.request<SubtitleSettings>('/api/v1/admin/settings/subtitles');
   }

   public async updateSubtitleSettings(
     payload: UpdateSubtitleSettingsPayload
   ): Promise<SubtitleSettings> {
     return this.request<SubtitleSettings>('/api/v1/admin/settings/subtitles', {
       method: 'PUT',
       body: JSON.stringify(payload),
     });
   }
   ```
3. Add unit assertions for `getSubtitleSettings` and `updateSubtitleSettings` in `web/src/api/client.test.ts`.

- [ ] **Step 2: Create `SubtitleSettingsPanel.tsx`, wire `Subtitles` tab in `AdminDashboard.tsx`, and add Vitest tests**

1. Create `web/src/components/admin/SubtitleSettingsPanel.tsx` following the exact visual style and lifecycle pattern of `MetadataSettingsPanel.tsx`:
   - Loads `api.getSubtitleSettings()` on mount.
   - **Preferred Subtitle Languages:** `<input id="subtitle-preferred-languages" />` + quick-toggle preset chips (`['en', 'ar', 'fr', 'es', 'de', 'ja', 'pt-br', 'zh']`).
   - **Hearing-Impaired (SDH) Subtitles:** 3 accessible toggle buttons (`Include`, `Prefer SDH`, `Exclude SDH`).
   - **OpenSubtitles.com Provider Section:** `Enable OpenSubtitles.com` checkbox, `Configured (••••...)` badge + `Clear OpenSubtitles Key` button (`aria-label="Clear OpenSubtitles Key"`), `<input id="opensubtitles-api-key" type="password" />`.
   - **SubDL.com Provider Section:** `Enable SubDL.com` checkbox, `Configured (••••...)` badge + `Clear SubDL Key` button (`aria-label="Clear SubDL Key"`), `<input id="subdl-api-key" type="password" />`.
   - **Save Subtitle Settings** submit button (`api.updateSubtitleSettings(...)`).
2. In `web/src/components/admin/AdminDashboard.tsx`:
   - Add `'subtitles'` to `AdminTab` union.
   - Import `Subtitles` icon from `lucide-react` and `SubtitleSettingsPanel` from `./SubtitleSettingsPanel`.
   - Render `Subtitles` tab button right after `Metadata & TMDb` and `{activeTab === 'subtitles' && <SubtitleSettingsPanel />}`.
3. Create `web/src/components/admin/SubtitleSettingsPanel.test.tsx` (testing load, language chip toggle, SDH preference switch, saving both provider keys, and clearing OpenSubtitles/SubDL keys) and add a tab switch test in `web/src/components/admin/AdminDashboard.test.tsx`.

- [ ] **Step 3: Upgrade `PlayerControls.tsx`, `CinemaPlayer.tsx`, `ItemDetailsModal.tsx`, and their Vitest suites**

1. **`CinemaPlayer.tsx` & `PlayerControls.tsx`:**
   - Update `PlayerControlsProps.onSearchSubtitles`:
     ```ts
     onSearchSubtitles?: (
       language: string
     ) => Promise<SubtitleSearchResult[] | OnlineSubtitleSearchResponse>;
     ```
   - In `CinemaPlayer.tsx`, update `handleSearchSubtitles` to return the full `OnlineSubtitleSearchResponse`:
     ```ts
     const handleSearchSubtitles = useCallback(
       async (language: string): Promise<OnlineSubtitleSearchResponse> => {
         return api.searchSubtitles(itemId, language.trim() || undefined);
       },
       [itemId]
     );
     ```
   - In `PlayerControls.tsx`:
     - Replace `"Search OpenSubtitles Online"` button copy with `"Search Subtitles Online"`.
     - Initialize `searchLang` to `''` with placeholder `"Languages (e.g. en, ar — blank uses server default)..."`, and track `providersConfigured` (`boolean`, default `true`) and `searchWarnings` (`string[]`).
     - In `handleSearch`: pass `searchLang.trim()` directly to `onSearchSubtitles(searchLang.trim())` (no longer forcing `'en'` when blank so the server uses `preferred_languages`!). Normalize the result: if `Array.isArray(res)` $\to$ `{ configured: true, matches: res }`, else `{ configured: res.configured, matches: res.matches || [], warnings: res.warnings || [], preferred_languages: res.preferred_languages }`. If `!searchLang.trim()` and `res.preferred_languages?.length`, pre-fill `searchLang` with `res.preferred_languages.join(', ')`.
     - When `hasSearched && !providersConfigured`, show actionable guidance: `"No online subtitle providers are configured. Add an OpenSubtitles or SubDL API key in Admin → Subtitles."` instead of `"No subtitles found for this language"`.
     - Render provider badge (`OpenSubtitles` / `SubDL`) when `match.provider` is set and `SDH` badge when `match.hearing_impaired` is `true`.
2. **`ItemDetailsModal.tsx`:**
   - Replace `"Search OpenSubtitles"` section heading with `"Search Subtitles Online"`.
   - Track `providersConfigured` (`boolean | null`) and `searchWarnings` (`string[]`) from `api.searchSubtitles(...)`; show the unconfigured provider notice when `providersConfigured === false` and `"No subtitles found matching your filter."` when `configured === true && matches.length === 0`.
   - Render provider badge (`OpenSubtitles` / `SubDL`) and `SDH` badge on search result cards.
   - On `Current Subtitle Tracks` rows where `track.source === 'downloaded'`, render a `Remove subtitle` button (`aria-label={`Remove subtitle ${track.title || track.language}`}`) calling `api.deleteSubtitle(track.id)` and refreshing `api.getSubtitles(itemId)`.
3. **Update & extend tests** in `PlayerControls.test.tsx`, `CinemaPlayer.test.tsx`, and `BrowseScreen.test.tsx` to cover:
   - `"Search Subtitles Online"` button label & empty-language server-default delegation.
   - `configured: false` admin guidance notice.
   - `OpenSubtitles` / `SubDL` and `SDH` badges on search results.
   - Deleting a downloaded subtitle track in `ItemDetailsModal`.

- [ ] **Step 4: Update documentation (`README.md`, `docs/CLIENT_GUIDE.md`, `packaging/systemd/kadr.env.example`) and run full verification**

1. Update `README.md` (Subtitle Management bullets + feature highlights), `docs/CLIENT_GUIDE.md` (Section 7.3 multi-provider `OpenSubtitles` + `SubDL` search/download contract and `GET`/`PUT /api/v1/admin/settings/subtitles`), and `packaging/systemd/kadr.env.example` (commented `# KADR_OPENSUBTITLES_API_KEY=` and `# KADR_SUBDL_API_KEY=` optional bootstrap env vars).
2. Run frontend & Rust verification suites:
   ```bash
   npm --prefix web test -- --run --maxWorkers=2
   npm --prefix web run build
   cargo test --workspace
   ```
   Expected: 100% of Vitest tests, TypeScript/Vite build, and Rust workspace unit/integration/E2E tests pass with zero warnings.

- [ ] **Step 5: Commit Task 4**

```bash
git add web/ README.md docs/CLIENT_GUIDE.md packaging/systemd/kadr.env.example
git commit -m "feat(web,docs): add Admin Subtitles settings panel, multi-provider badges, and docs"
```
