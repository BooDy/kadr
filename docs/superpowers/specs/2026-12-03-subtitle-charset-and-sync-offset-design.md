# Legacy Subtitle Charset Normalization & In-Player Live Sync Offset Design (`v0.6` Part 1)

**Date:** 2026-12-03  
**Status:** Approved

---

## 1. Overview & Goals

Deliver **Part 1 of 2** of the **`v0.6` Subtitle Engine Completion** milestone on the path to `v1.0.0`:

1. **Part 1 (this spec):** Pure-Rust Legacy Charset Auto-Normalization (`UTF-8`, `UTF-16LE` / `UTF-16BE`, `Windows-1256` Arabic, and `Windows-1252` / `ISO-8859-1` Western Latin $\to$ `UTF-8`) across `.srt`, `.vtt`, `.ass` / `.ssa`, and `.nfo` sidecars/downloads with one-time `.charset_v2` WebVTT cache self-healing, plus In-Player Live Subtitle Sync Offset (`±5.0s` in `50ms` steps) in Web `CinemaPlayer`.
2. **Part 2 (next spec):** Admin-Persisted Subtitle Provider Settings (`OpenSubtitles` + `SubDL` API keys and preferred languages in SQLite `settings`), release-aware multi-provider search & download, and Admin UI configuration.

*(AI/LLM subtitle translation is deferred to out-of-process plugins / post-`1.0`.)*

### 1.1 Primary Goals

- **Eliminate Mojibake Across Legacy Arabic & Western Archives:** Replace lossy `String::from_utf8_lossy` handling in subtitle and `.nfo` sidecar ingestion/delivery with deterministic pure-Rust decoding into valid `UTF-8` across `UTF-8` (with or without BOM), `UTF-16LE` / `UTF-16BE` (including surrogate pairs), `Windows-1256` (Arabic), and `Windows-1252` (superset of `ISO-8859-1`).
- **Zero-Iconv `.ass` / `.ssa` Compatibility:** Pre-normalize non-UTF-8 / UTF-16 `.ass` and `.ssa` files into temporary UTF-8 files before invoking `ffmpeg -c:s webvtt`, ensuring static `musl` or minimal `ffmpeg` builds work without `libiconv`.
- **Automatic WebVTT Cache Self-Healing:** Introduce a one-time `<cache_dir>/.charset_v2` stamp in `SubtitleDeliveryService::with_dirs` that sweeps stale pre-`v0.6` `<subtitle_id>.vtt` cache files on first startup after upgrade while keeping `<cache_dir>/{subtitle_id}.vtt` as the canonical cached filename.
- **Instant, Drift-Free Live Subtitle Sync Offset (`±5.0s`, `50ms` Steps):** Allow viewers in Web `CinemaPlayer` to shift active subtitle cues by `-5.00s..=+5.00s` in `0.05s` (`50ms`) increments via Subtitles popover controls (`-50ms`, range slider, `+50ms`, `Reset`) and `G` / `H` keyboard shortcuts, composed losslessly with HLS `timeOffset` seeks.
- **Ephemeral Per-Item Scope:** Keep `subtitleOffsetSeconds` in `CinemaPlayer` memory for the active `itemId` (surviving seeks, Direct Play $\to$ HLS fallbacks, and subtitle track switches within that session, and resetting cleanly to `0` on `itemId` change or player close).

### 1.2 Architectural Invariants Preserved

- **Zero New Cargo or npm Dependencies:** `kadr-core` retains its minimal dependency footprint (`serde`, `serde_json`, `thiserror`) via compact `const [char; 128]` lookup tables for `0x80..=0xFF`; `musl` static compilation remains unaffected.
- **Zero Database Schema Migrations:** Ephemeral per-session sync offsets require no SQLite schema changes or extra API roundtrips.
- **Bounded File Memory:** Text sidecar/downloaded subtitle normalization enforces a strict `16 MiB` (`16 * 1024 * 1024` bytes) file-size guard prior to reading into memory, preventing runaway allocations on misnamed media files.

---

## 2. Backend Architecture (`kadr-core`, `kadr-ingest`, `kadr-server`)

### 2.1 Pure-Rust Charset Decoder (`crates/kadr-core/src/subtitles/charset.rs`)

Add module `kadr_core::subtitles::charset` and re-export `DetectedCharset`, `detect_and_decode_bytes`, and `decode_subtitle_bytes` from `kadr_core::subtitles`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedCharset {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1256,
    Windows1252,
}

pub fn detect_and_decode_bytes<'a>(
    bytes: &'a [u8],
    language_hint: Option<&str>,
) -> (std::borrow::Cow<'a, str>, DetectedCharset);

pub fn decode_subtitle_bytes<'a>(
    bytes: &'a [u8],
    language_hint: Option<&str>,
) -> std::borrow::Cow<'a, str>;
```

#### Detection & Decoding Order

1. **BOM Inspection:**
   - `EF BB BF` (`UTF-8` BOM): If `&bytes[3..]` is valid UTF-8, return `(Cow::Borrowed(s), DetectedCharset::Utf8)`; otherwise fall through on `&bytes[3..]` to single-byte codepage detection.
   - `FF FE` (`UTF-16LE` BOM): Decode `&bytes[2..]` via `char::decode_utf16` over little-endian `u16` pairs (replacing unpaired surrogates with `U+FFFD` and ignoring a trailing odd byte), returning `(Cow::Owned(s), DetectedCharset::Utf16Le)`.
   - `FE FF` (`UTF-16BE` BOM): Decode `&bytes[2..]` via `char::decode_utf16` over big-endian `u16` pairs, returning `(Cow::Owned(s), DetectedCharset::Utf16Be)`.
2. **BOM-less UTF-16 Heuristic:**
   - If `bytes.len() >= 4` and at least `30%` of even-indexed or odd-indexed bytes in the first `512` bytes are `0x00` (with valid ASCII range non-zero partner bytes, typical of BOM-less UTF-16 `.srt` files), decode as `Utf16Be` (even `0x00`s) or `Utf16Le` (odd `0x00`s).
3. **Zero-Copy Valid UTF-8 Fast Path:**
   - `if let Ok(valid) = std::str::from_utf8(bytes)` $\to$ return `(Cow::Borrowed(valid), DetectedCharset::Utf8)` with zero heap allocations.
4. **Single-Byte Legacy Codepage (`Windows-1256` vs `Windows-1252`):**
   - **Explicit Hint Check:** Normalize `language_hint` (`trim`, lowercase, split on `-` / `_` / `;`).
     - If hint matches `"ar"`, `"ara"`, `"arabic"`, `"windows-1256"`, `"cp1256"`, or `"iso-8859-6"` $\to$ `DetectedCharset::Windows1256`.
     - If hint matches `"windows-1252"`, `"cp1252"`, `"iso-8859-1"`, `"latin1"`, `"en"`, `"eng"`, `"fr"`, `"fre"`, `"fra"`, `"es"`, `"spa"`, `"de"`, `"ger"`, `"deu"`, `"it"`, `"ita"`, `"pt"`, `"por"` $\to$ `DetectedCharset::Windows1252`.
   - **Byte-Distribution Heuristic (when `language_hint` is `None`, `""`, `"und"`, or unrecognized):**
     - Inspect up to the first `8192` bytes:
       - Count `ascii_alpha` (`b'A'..=b'Z' | b'a'..=b'z'`), `high_bytes` (`0x80..=0xFF`), `cp1256_arabic_letters` (`0xC1..=0xDA`, `0xDD..=0xDF`, `0xE1`, `0xE3..=0xE6`, `0xEC..=0xED`, `0xF0..=0xFA`, plus Arabic punctuation `0xA1`, `0xAC`, `0xBA`, `0xBF`), and `adjacent_arabic_pairs` (two consecutive bytes both in `cp1256_arabic_letters`, since Arabic words consist of connected `Windows-1256` high bytes whereas Western `Windows-1252` text has isolated accented bytes surrounded by ASCII letters).
       - Select `DetectedCharset::Windows1256` when `high_bytes >= 4` and `(adjacent_arabic_pairs * 2 >= high_bytes || (cp1256_arabic_letters * 4 >= high_bytes * 3 && high_bytes > ascii_alpha))`; otherwise select `DetectedCharset::Windows1252`.
   - **Codepage Tables (`0x80..=0xFF`):**
     - `WINDOWS_1252_HIGH: [char; 128]`: Official WHATWG `windows-1252` mapping (`0x80` `'€'`, `0x85` `'…'`, `0x91..=0x94` curly quotes, `0xA0..=0xFF` `ISO-8859-1` supplement; the 5 undefined C1 slots `0x81, 0x8D, 0x8F, 0x90, 0x9D` map to `U+FFFD`).
     - `WINDOWS_1256_HIGH: [char; 128]`: Official WHATWG `windows-1256` mapping covering Arabic letters (`ء` through `ي`), Persian/Urdu extensions (`پ`, `چ`, `ژ`, `ک`, `گ`, `ے`), Arabic punctuation (`،`, `؛`, `؟`), tatweel (`ـ`), harakat (`ً`..`ْ`), and directional marks (`U+200C`..`U+200F`).

### 2.2 Transcoder & Format Extensions (`crates/kadr-core/src/subtitles/` & `crates/kadr-ingest/`)

1. **`SubtitleFormat::from_extension` & `from_str` (`crates/kadr-core/src/subtitles.rs`)**:
   - Map `"ssa"` alongside `"ass"` to `SubtitleFormat::Ass` so `.ssa` sidecar files are discovered and converted identically to `.ass`.
   - Add `"ssa"` to `is_non_language_keyword` in `crates/kadr-ingest/src/sidecars/subtitles.rs` and include `"ssa"` in sidecar extension scanning.
2. **`srt_to_webvtt_bytes` (`crates/kadr-core/src/subtitles/transcoder.rs`)**:
   - Add `pub fn srt_to_webvtt_bytes<W: std::io::Write>(bytes: &[u8], language_hint: Option<&str>, writer: W) -> std::io::Result<()>`:
     - Decodes `bytes` via `decode_subtitle_bytes(bytes, language_hint)` and feeds `std::io::Cursor::new(decoded.as_bytes())` into `srt_to_webvtt_stream` (which now processes guaranteed-valid UTF-8 with BOM already stripped).
   - Keep `srt_to_webvtt` and `srt_to_webvtt_stream` intact for existing callers.
3. **`.nfo` Sidecar Decoding (`crates/kadr-ingest/src/sidecars/nfo.rs`)**:
   - Inspect the first `256` ASCII bytes for an optional XML declaration `encoding="..."` attribute (e.g. `<?xml version="1.0" encoding="windows-1256"?>` or `encoding="ISO-8859-1"`) and pass that encoding label as `language_hint` into `decode_subtitle_bytes(&bytes, xml_encoding_hint.as_deref())`.
   - Parse the resulting UTF-8 `&str` via `quick_xml::Reader::from_str`, preserving accented European titles (`Amélie`) and Arabic `.nfo` plots/credits cleanly.

### 2.3 `SubtitleDeliveryService` Normalization & Cache Upgrade (`crates/kadr-server/src/subtitles/service.rs` & `subtitle_routes.rs`)

1. **Bounded Text Reader (`MAX_SUBTITLE_TEXT_BYTES = 16 * 1024 * 1024`)**:
   - Before reading any sidecar or downloaded text subtitle file (`.srt`, `.vtt`, `.ass`/`.ssa`), inspect `tokio::fs::metadata(source_path).await?.len()`. If `len > MAX_SUBTITLE_TEXT_BYTES`, return `SubtitleServiceError::ExtractionFailed("Subtitle file exceeds 16 MiB limit".into())`.
2. **One-Time Cache Stamp Self-Healing (`<cache_dir>/.charset_v2`)**:
   - Keep `<cache_dir>/{subtitle_id}.vtt` as the canonical cached WebVTT path (preserving existing cache path contracts across tests and tooling).
   - Inside `SubtitleDeliveryService::with_dirs`, check for `<cache_dir>/.charset_v2`. If absent, sweep pre-existing numeric `<id>.vtt` files (`extension == "vtt"` and `file_stem` all ASCII digits) in `cache_dir` and write `.charset_v2`, ensuring pre-`v0.6` replacement-character (`U+FFFD`) cached `.vtt` files are regenerated cleanly on upgrade with zero per-request overhead.
3. **Online Subtitle Download Normalization (`crates/kadr-server/src/api/subtitle_routes.rs`)**:
   - In `download_subtitle`, normalize downloaded subtitle bytes via `decode_subtitle_bytes(&bytes, Some(&body.language))` before writing `<data_dir>/subtitles/{item_id}/{file_id}.srt` so stored downloaded `.srt` files on disk are always valid UTF-8.
4. **Format-Specific Normalization**:
   - **Embedded Tracks (`SubtitleSource::Embedded`)**: Unchanged (`ffmpeg -map 0:{stream_index} -c:s webvtt -f webvtt` writing to `{subtitle_id}.vtt`).
   - **`.ass` / `.ssa` Sidecar or Downloaded Tracks (`SubtitleFormat::Ass`)**:
     - Read raw bytes (bounded to `16 MiB`) and decode via `detect_and_decode_bytes(&bytes, Some(&track.language))`.
     - If already `DetectedCharset::Utf8` and `!bytes.starts_with(b"\xef\xbb\xbf")`, pass `source_path` directly to `ffmpeg`; otherwise write the normalized UTF-8 text to a sibling temp file `<cache_dir>/{subtitle_id}.utf8_input.{uuid}.ass`, invoke `execute_ffmpeg_to_webvtt` against that UTF-8 temp file, and unconditionally delete the `.utf8_input.{uuid}.ass` temp file afterwards (on both success and error/timeout).
   - **`.vtt` Sidecar or Downloaded Tracks (`SubtitleFormat::Vtt`)**:
     - Read raw bytes (`<= 16 MiB`) and decode via `decode_subtitle_bytes(&bytes, Some(&track.language))` (stripping any UTF-8/UTF-16 BOM).
     - If trimmed leading text starts with `"WEBVTT"`, write the normalized UTF-8 bytes directly to `tmp_path` and atomically rename to `{subtitle_id}.vtt`; otherwise fall back to `srt_to_webvtt_bytes` (handling `.srt` files misnamed with `.vtt` extension, preserving existing fallback behavior).
   - **`.srt` / Other Text Sidecar or Downloaded Tracks**:
     - Read raw bytes (`<= 16 MiB`) and run `srt_to_webvtt_bytes(&bytes, Some(&track.language), &mut writer)` inside `spawn_blocking`, then atomically rename `tmp_path` to `{subtitle_id}.vtt`.

---

## 3. Frontend Architecture (`web/src/player/` & `web/src/components/player/`)

### 3.1 Cue Timing Composition (`web/src/player/useHlsPlayback.ts`)

Extend `syncCueOffsets` with an optional third parameter defaulting to `0`:

```typescript
export const SUBTITLE_OFFSET_MIN_SECONDS = -5.0;
export const SUBTITLE_OFFSET_MAX_SECONDS = 5.0;
export const SUBTITLE_OFFSET_STEP_SECONDS = 0.05;

export function clampSubtitleOffset(seconds: number): number {
  if (!Number.isFinite(seconds)) return 0;
  const clamped = Math.min(
    SUBTITLE_OFFSET_MAX_SECONDS,
    Math.max(SUBTITLE_OFFSET_MIN_SECONDS, seconds)
  );
  const quantized = Math.round(clamped / SUBTITLE_OFFSET_STEP_SECONDS) * SUBTITLE_OFFSET_STEP_SECONDS;
  // Normalize -0 to 0 and round to 2 decimal places
  const normalized = Number(quantized.toFixed(2));
  return Object.is(normalized, -0) ? 0 : normalized;
}

export function formatSubtitleOffset(seconds: number): string {
  const clean = clampSubtitleOffset(seconds);
  if (clean === 0) return '0.00s';
  return `${clean > 0 ? '+' : ''}${clean.toFixed(2)}s`;
}

export function syncCueOffsets(
  video: HTMLVideoElement | null,
  timeOffset: number,
  subtitleOffsetSeconds = 0
): void
```

- **Sign & Clamping Semantics:**
  - `effectiveShift = subtitleOffsetSeconds - (timeOffset > 0 ? timeOffset : 0)`
  - `nextStart = Math.max(0, cue.__kadrOrigStart + effectiveShift)`
  - `nextEnd = Math.max(0, cue.__kadrOrigEnd + effectiveShift)`
  - Positive `subtitleOffsetSeconds` (`+0.25s`) delays cues to appear later; negative `subtitleOffsetSeconds` (`-0.25s`) advances cues to appear earlier.
  - Because `cue.__kadrOrigStart` and `cue.__kadrOrigEnd` are captured once from the unmodified `VTTCue`, repeated slider movements and HLS `timeOffset` updates are 100% idempotent and never drift.
  - Preserves `startTime <= endTime` ordering across intermediate `VTTCue` property assignments (`if (nextStart > cue.endTime) { cue.endTime = nextEnd; cue.startTime = nextStart; } else { cue.startTime = nextStart; cue.endTime = nextEnd; }`).

### 3.2 `CinemaPlayer` State, `<track onLoad>` & Hotkeys (`web/src/components/player/CinemaPlayer.tsx`)

- **State & Lifecycle:**
  - `const [subtitleOffsetSeconds, setSubtitleOffsetSeconds] = useState<number>(0);`
  - Reset `setSubtitleOffsetSeconds(0)` inside the per-`itemId` reset `useEffect([itemId])`.
  - Pass `subtitleOffsetSeconds` into both:
    - `useEffect` (`syncCueOffsets(videoRef.current, timeOffset, subtitleOffsetSeconds)` with dependency `[activeSubtitleId, subtitles, timeOffset, subtitleOffsetSeconds]`), and
    - `<track onLoad={() => syncCueOffsets(videoRef.current, timeOffset, subtitleOffsetSeconds)} />`.
- **Keyboard Shortcuts (`G` / `H`):**
  - Inside `handleKeyDown` (when target is not an editable `INPUT` / `TEXTAREA` / `SELECT` / `contentEditable`, and `!e.ctrlKey && !e.metaKey && !e.altKey`):
    - `case 'g': case 'G':` when `activeSubtitleId !== null`: `e.preventDefault(); setSubtitleOffsetSeconds((prev) => clampSubtitleOffset(prev - SUBTITLE_OFFSET_STEP_SECONDS));`
    - `case 'h': case 'H':` when `activeSubtitleId !== null`: `e.preventDefault(); setSubtitleOffsetSeconds((prev) => clampSubtitleOffset(prev + SUBTITLE_OFFSET_STEP_SECONDS));`

### 3.3 Subtitles Popover Sync Controls (`web/src/components/player/PlayerControls.tsx`)

Extend `PlayerControlsProps` with optional props (keeping existing test mounts clean):
- `subtitleOffsetSeconds?: number;` (defaults to `0`)
- `onSubtitleOffsetChange?: (offsetSeconds: number) => void;`

When `isSubtitlesMenuOpen && popoverView === 'list' && activeSubtitleId !== null && onSubtitleOffsetChange`:
- Render a compact **Sync Offset** section between the track list and the `+ Search & Download Online` footer button:
  - **Header Row:**
    - Left label: `Sync Offset` (`text-[11px] font-semibold uppercase tracking-wider text-muted`)
    - Right status + reset: monospace badge (`data-testid="subtitle-offset-value"`, displaying `formatSubtitleOffset(subtitleOffsetSeconds)`, tinted `text-accent` when non-zero) and, when `subtitleOffsetSeconds !== 0`, a **Reset** button (`aria-label="Reset subtitle offset"`) calling `onSubtitleOffsetChange(0)`.
  - **Controls Row:**
    - **`-50ms` Button:** `aria-label="Advance subtitles 50ms"`, disabled at `-5.0`, calls `onSubtitleOffsetChange(clampSubtitleOffset(subtitleOffsetSeconds - 0.05))`.
    - **Range Slider:** `<input type="range" aria-label="Subtitle sync offset" min={-5} max={5} step={0.05} value={subtitleOffsetSeconds} onChange={(e) => onSubtitleOffsetChange(clampSubtitleOffset(Number(e.target.value)))} />` (note: `CinemaPlayer`'s `handleKeyDown` already allows `<input type="range">` native arrow keys or we `e.stopPropagation()` on `ArrowLeft` / `ArrowRight` on the offset slider so dragging/nudging the slider with arrow keys adjusts subtitle offset by `50ms` instead of seeking the video by `10s`!).
    - **`+50ms` Button:** `aria-label="Delay subtitles 50ms"`, disabled at `+5.0`, calls `onSubtitleOffsetChange(clampSubtitleOffset(subtitleOffsetSeconds + 0.05))`.
  - All interactive controls include Kadr's keyboard/TV focus ring (`focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none`).

---

## 4. Error Handling & Edge Cases

- **Oversized / Misnamed Binary Sidecar (`> 16 MiB`):** Rejected cleanly with `SubtitleServiceError::ExtractionFailed` (`500 Failed to stream subtitle`) without allocating huge buffers.
- **Truncated / Odd-Length UTF-16 or Unpaired Surrogates:** Decoded safely without panics (`U+FFFD` replacement for invalid surrogate halves; trailing odd byte ignored).
- **Cues Shifted Below `0.0s` (`origEnd + effectiveShift <= 0`):** Both `startTime` and `endTime` clamp to `0`, preventing negative-timestamp `DOMException` throws on `VTTCue` while keeping the cue harmlessly zero-duration at `0.000s` (and restoring its exact original `origStart..origEnd` window if the user later shifts back positively!).
- **Arrow Keys While Focused on Offset Slider:** `onKeyDown` on the `<input aria-label="Subtitle sync offset">` calls `e.stopPropagation()` for `ArrowLeft`, `ArrowRight`, `ArrowUp`, and `ArrowDown` so keyboard slider adjustments do not trigger `CinemaPlayer`'s global `±10s` seek or `±10%` volume shortcuts.

---

## 5. Testing Strategy

1. **`kadr-core` Unit Tests (`crates/kadr-core/tests/subtitles_test.rs` & `transcoder.rs`):**
   - `UTF-8` (zero-copy `Cow::Borrowed` verification) and `UTF-8` BOM stripping.
   - `UTF-16LE` & `UTF-16BE` BOM + BOM-less heuristic + emoji surrogate pairs (`\u{1F3AC}`).
   - `Windows-1256` Arabic `.srt` bytes (`"مرحبا بكم في كادر"`, punctuation `،` `؟`) both with `"ara"` / `"ar-EG"` hint and with `"und"` / `None` heuristic auto-detection.
   - `Windows-1252` Western European `.srt` bytes (`"Amélie — «Ça marche!»"`, curly quotes, `€`) with `"fre"` / `"und"` hints.
   - `.ssa` extension mapping to `SubtitleFormat::Ass`.
2. **`kadr-ingest` Unit Tests (`crates/kadr-ingest/tests/sidecar_test.rs` & `sidecar_subtitles_test.rs`):**
   - `Windows-1252` (`Amélie`) and `Windows-1256` Arabic `.nfo` sidecars (both heuristic and `<?xml encoding="..."?>` header) preserving exact characters without lossy truncation.
   - `.ssa` sidecar subtitle discovery alongside `.ass`, `.srt`, and `.vtt`.
3. **`kadr-server` Integration Tests (`crates/kadr-server/tests/subtitle_service_test.rs` & `tests/e2e_subtitles_test.rs`):**
   - Streaming `/api/v1/subtitles/{id}/stream.vtt` for `Windows-1256` Arabic `.srt`, `UTF-16LE` `.srt`, `Windows-1252` `.vtt`, and `Windows-1256` `.ass` sidecars returns valid UTF-8 WebVTT containing exact decoded Arabic/accented text.
   - Pre-existing `<id>.vtt` mojibake cache file written prior to `.charset_v2` stamp is purged on `SubtitleDeliveryService` initialization and regenerated cleanly on next request.
4. **Frontend Vitest Suites (`useHlsPlayback.test.tsx`, `PlayerControls.test.tsx`, `CinemaPlayer.test.tsx`):**
   - `clampSubtitleOffset`, `formatSubtitleOffset`, and `syncCueOffsets` composition across positive/negative `subtitleOffsetSeconds` + HLS `timeOffset` without cumulative drift or `VTTCue` `startTime > endTime` throws.
   - `PlayerControls` Subtitles popover: Sync Offset controls hidden when `Off`, visible when a track is active, `-50ms` / `+50ms` / slider / `Reset` interactions, `-5.0s` & `+5.0s` boundary disabling, and `ArrowLeft`/`ArrowRight` propagation isolation on the offset slider.
   - `CinemaPlayer`: `G` / `H` hotkeys shifting active cues by `±50ms`, `<track onLoad>` applying active offset, and automatic reset to `0.00s` on `itemId` change.
