# Legacy Subtitle Charset Normalization & In-Player Live Sync Offset Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Decode legacy `Windows-1256` (Arabic), `Windows-1252` / `ISO-8859-1` (Western Latin), and `UTF-16LE` / `UTF-16BE` subtitle and `.nfo` sidecars cleanly into `UTF-8` with one-time `.charset_v2` WebVTT cache self-healing, and add an instant `±5.0s` (`50ms` step) live subtitle sync offset slider + `G`/`H` hotkeys in Web `CinemaPlayer`.

**Architecture:** A pure-Rust, zero-dependency `kadr_core::subtitles::charset` decoder normalizes raw subtitle and `.nfo` bytes into UTF-8 across `kadr-core` (`srt_to_webvtt_bytes`), `kadr-ingest` (`nfo.rs` & `.ssa` sidecar discovery), and `kadr-server` (`SubtitleDeliveryService` across `.srt`, `.vtt`, and `.ass`/`.ssa` plus `subtitle_routes` downloads, guarded by a `16 MiB` text file cap and a `<cache_dir>/.charset_v2` stamp). On the frontend, `syncCueOffsets` in `useHlsPlayback.ts` composes `subtitleOffsetSeconds` (`-5.0..=+5.0`, `0.05s` step) losslessly with HLS `timeOffset` using immutable `__kadrOrigStart` / `__kadrOrigEnd` anchors, surfaced via Subtitles popover controls in `PlayerControls.tsx` and `G` / `H` shortcuts + `<track onLoad>` sync in `CinemaPlayer.tsx`.

**Tech Stack:** Rust (`kadr-core`, `kadr-ingest`, `kadr-server`, `tokio`, `quick-xml`), React 19, TypeScript, Vitest, Testing Library, Tailwind CSS.

## Global Constraints

- **Zero New Cargo or npm Dependencies:** `crates/kadr-core/Cargo.toml` must retain only `serde`, `serde_json`, and `thiserror`; `web/package.json` must add zero packages.
- **Zero Database Migrations:** Ephemeral per-item `subtitleOffsetSeconds` lives in `CinemaPlayer` memory and resets to `0` when `itemId` changes or the player closes.
- **Bounded Text Allocation (`16 MiB`):** Sidecar and downloaded text subtitle files exceeding `16 * 1024 * 1024` bytes must fail cleanly with `SubtitleServiceError::ExtractionFailed("Subtitle file exceeds 16 MiB limit".to_string())` before reading bytes into memory.
- **Canonical Cache Path Preserved:** Cached WebVTT files remain at `<cache_dir>/{subtitle_id}.vtt`; stale pre-`v0.6` numeric `<id>.vtt` files are swept once on `SubtitleDeliveryService::with_dirs` startup when `<cache_dir>/.charset_v2` is absent.
- **Work Directly on `main`:** Commit each completed task directly on `main` without pushing to `origin`.
- **Zero Warnings Gate:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cd web && npm test -- --run`, and `cd web && npm run build` must all pass with exit code `0`.

---

## File Map

- **Create:** `crates/kadr-core/src/subtitles/charset.rs` — Pure-Rust `DetectedCharset`, `detect_and_decode_bytes`, and `decode_subtitle_bytes` (BOM detection, BOM-less UTF-16 heuristic, zero-copy UTF-8 fast path, official `WINDOWS_1256_HIGH` & `WINDOWS_1252_HIGH` lookup tables, and language-hint + Arabic adjacent-byte-run heuristic).
- **Modify:** `crates/kadr-core/src/subtitles.rs` — Declare `pub mod charset;`, re-export `charset::{decode_subtitle_bytes, detect_and_decode_bytes, DetectedCharset}` and `transcoder::srt_to_webvtt_bytes`, and map `"ssa"` alongside `"ass"` to `SubtitleFormat::Ass` in `from_extension` & `from_str`.
- **Modify:** `crates/kadr-core/src/subtitles/transcoder.rs` — Add `pub fn srt_to_webvtt_bytes<W: std::io::Write>(bytes: &[u8], language_hint: Option<&str>, writer: W) -> std::io::Result<()>`.
- **Modify:** `crates/kadr-core/tests/subtitles_test.rs` — Unit & integration tests for charset detection/decoding, `srt_to_webvtt_bytes`, and `.ssa` format parsing.
- **Modify:** `crates/kadr-ingest/src/sidecars/nfo.rs` — Extract optional XML `encoding="..."` hint and decode `.nfo` bytes via `decode_subtitle_bytes`, updating `test_non_utf8_lossy_graceful_handling` to assert exact `"Amélie"` and adding `Windows-1256` Arabic `.nfo` coverage.
- **Modify:** `crates/kadr-ingest/src/sidecars/subtitles.rs` & `crates/kadr-ingest/tests/sidecar_subtitles_test.rs` — Add `"ssa"` to `is_non_language_keyword` and verify `.ssa` sidecar discovery.
- **Modify:** `crates/kadr-server/src/subtitles/service.rs` & `crates/kadr-server/src/api/subtitle_routes.rs` — Add `MAX_SUBTITLE_TEXT_BYTES` (`16 MiB`), `.charset_v2` one-time cache self-healing stamp, charset normalization across `.srt`, `.vtt`, `.ass`/`.ssa` (via UTF-8 temp file before `ffmpeg`), and UTF-8 normalization on online subtitle download save.
- **Modify:** `crates/kadr-server/tests/subtitle_service_test.rs` & `tests/e2e_subtitles_test.rs` — Integration and E2E tests for `Windows-1256` Arabic `.srt`/`.ass`, `Windows-1252` `.vtt`, `UTF-16LE` `.srt`, `16 MiB` limit rejection, and `.charset_v2` stale cache purge.
- **Modify:** `web/src/player/useHlsPlayback.ts` & `web/src/player/useHlsPlayback.test.tsx` — Add `SUBTITLE_OFFSET_MIN_SECONDS` (`-5.0`), `SUBTITLE_OFFSET_MAX_SECONDS` (`5.0`), `SUBTITLE_OFFSET_STEP_SECONDS` (`0.05`), `clampSubtitleOffset`, `formatSubtitleOffset`, and 3-parameter `syncCueOffsets(video, timeOffset, subtitleOffsetSeconds = 0)`.
- **Modify:** `web/src/components/player/PlayerControls.tsx` & `web/src/components/player/PlayerControls.test.tsx` — Add `subtitleOffsetSeconds` & `onSubtitleOffsetChange` props and render the **Sync Offset** section (`-50ms`, range slider with arrow-key `stopPropagation()`, `+50ms`, and `Reset`) inside the Subtitles `list` popover when a track is active.
- **Modify:** `web/src/components/player/CinemaPlayer.tsx`, `web/src/components/player/CinemaPlayer.test.tsx`, `README.md`, & `docs/CLIENT_GUIDE.md` — Wire `subtitleOffsetSeconds` state, per-`itemId` reset, `useEffect` + `<track onLoad>` cue sync, `G`/`H` keyboard shortcuts, and update documentation.

---

### Task 1: Pure-Rust Charset Decoder, `srt_to_webvtt_bytes` & `.ssa` Format Support (`kadr-core`)

**Files:**
- Create: `crates/kadr-core/src/subtitles/charset.rs`
- Modify: `crates/kadr-core/src/subtitles.rs`
- Modify: `crates/kadr-core/src/subtitles/transcoder.rs`
- Test: `crates/kadr-core/tests/subtitles_test.rs`

**Interfaces:**
- Consumes: Rust `std` only (`std::borrow::Cow`, `char::decode_utf16`, `std::str::from_utf8`).
- Produces:
  - `kadr_core::subtitles::DetectedCharset` (`Utf8`, `Utf16Le`, `Utf16Be`, `Windows1256`, `Windows1252`)
  - `kadr_core::subtitles::detect_and_decode_bytes<'a>(bytes: &'a [u8], language_hint: Option<&str>) -> (Cow<'a, str>, DetectedCharset)`
  - `kadr_core::subtitles::decode_subtitle_bytes<'a>(bytes: &'a [u8], language_hint: Option<&str>) -> Cow<'a, str>`
  - `kadr_core::subtitles::srt_to_webvtt_bytes<W: std::io::Write>(bytes: &[u8], language_hint: Option<&str>, writer: W) -> std::io::Result<()>`
  - `SubtitleFormat::from_extension("ssa") == SubtitleFormat::Ass` and `"ssa".parse::<SubtitleFormat>() == Ok(SubtitleFormat::Ass)`

- [ ] **Step 1: Write failing tests in `crates/kadr-core/tests/subtitles_test.rs`**

Append the following tests to `crates/kadr-core/tests/subtitles_test.rs`:

```rust
use std::borrow::Cow;
use kadr_core::subtitles::{
    decode_subtitle_bytes, detect_and_decode_bytes, srt_to_webvtt_bytes, DetectedCharset,
};

#[test]
fn test_ssa_extension_and_from_str_map_to_ass() {
    assert_eq!(SubtitleFormat::from_extension("ssa"), SubtitleFormat::Ass);
    assert_eq!(SubtitleFormat::from_extension(".SSA"), SubtitleFormat::Ass);
    assert_eq!("ssa".parse::<SubtitleFormat>(), Ok(SubtitleFormat::Ass));
    assert_eq!("SSA".parse::<SubtitleFormat>(), Ok(SubtitleFormat::Ass));
}

#[test]
fn test_charset_utf8_zero_copy_and_bom_stripping() {
    let plain = "1\n00:00:01,000 --> 00:00:02,000\nمرحبا — Amélie\n";
    let (decoded, kind) = detect_and_decode_bytes(plain.as_bytes(), None);
    assert_eq!(kind, DetectedCharset::Utf8);
    assert!(matches!(decoded, Cow::Borrowed(_)));
    assert_eq!(decoded, plain);

    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(plain.as_bytes());
    let (decoded_bom, kind_bom) = detect_and_decode_bytes(&with_bom, None);
    assert_eq!(kind_bom, DetectedCharset::Utf8);
    assert!(matches!(decoded_bom, Cow::Borrowed(_)));
    assert_eq!(decoded_bom, plain);
}

#[test]
fn test_charset_utf16le_and_utf16be_with_surrogate_pairs() {
    let sample = "1\r\n00:00:01,000 --> 00:00:03,000\r\nكادر 🎬 Cinema\r\n";

    let mut le_bytes = vec![0xFF, 0xFE];
    for unit in sample.encode_utf16() {
        le_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let (decoded_le, kind_le) = detect_and_decode_bytes(&le_bytes, None);
    assert_eq!(kind_le, DetectedCharset::Utf16Le);
    assert_eq!(decoded_le, sample);

    let mut be_bytes = vec![0xFE, 0xFF];
    for unit in sample.encode_utf16() {
        be_bytes.extend_from_slice(&unit.to_be_bytes());
    }
    let (decoded_be, kind_be) = detect_and_decode_bytes(&be_bytes, None);
    assert_eq!(kind_be, DetectedCharset::Utf16Be);
    assert_eq!(decoded_be, sample);

    // BOM-less UTF-16LE heuristic
    let mut bomless_le = Vec::new();
    for unit in sample.encode_utf16() {
        bomless_le.extend_from_slice(&unit.to_le_bytes());
    }
    let (decoded_bomless, kind_bomless) = detect_and_decode_bytes(&bomless_le, None);
    assert_eq!(kind_bomless, DetectedCharset::Utf16Le);
    assert_eq!(decoded_bomless, sample);
}

#[test]
fn test_charset_windows_1256_arabic_with_hint_and_heuristic() {
    // "مرحبا بكم في كادر، كيف الحال؟" in Windows-1256:
    // م(E3) ر(D1) ح(CD) ب(C8) ا(C7) ' ' ب(C8) ك(DF) م(E3) ' ' ف(DD) ي(ED) ' ' ك(DF) ا(C7) د(CF) ر(D1) ،(A1) ' ' ك(DF) ي(ED) ف(DD) ' ' ا(C7) ل(E1) ح(CD) ا(C7) ل(E1) ؟(BF)
    let mut srt_cp1256 = Vec::new();
    srt_cp1256.extend_from_slice(b"1\r\n00:00:02,000 --> 00:00:05,500\r\n");
    srt_cp1256.extend_from_slice(&[
        0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b' ', 0xC8, 0xDF, 0xE3, b' ', 0xDD, 0xED, b' ', 0xDF, 0xC7,
        0xCF, 0xD1, 0xA1, b' ', 0xDF, 0xED, 0xDD, b' ', 0xC7, 0xE1, 0xCD, 0xC7, 0xE1, 0xBF,
    ]);
    srt_cp1256.extend_from_slice(b"\r\n");

    // 1. With "ara" / "ar-EG" hint
    let (decoded_hint, kind_hint) = detect_and_decode_bytes(&srt_cp1256, Some("ar-EG"));
    assert_eq!(kind_hint, DetectedCharset::Windows1256);
    assert!(decoded_hint.contains("مرحبا بكم في كادر، كيف الحال؟"));

    // 2. Without hint ("und" / None) via adjacent Arabic byte-run heuristic
    let (decoded_auto, kind_auto) = detect_and_decode_bytes(&srt_cp1256, Some("und"));
    assert_eq!(kind_auto, DetectedCharset::Windows1256);
    assert_eq!(decoded_auto, decoded_hint);

    // 3. Full SRT -> WebVTT byte conversion
    let mut vtt_out = Vec::new();
    srt_to_webvtt_bytes(&srt_cp1256, Some("ara"), &mut vtt_out).expect("srt_to_webvtt_bytes");
    let vtt = String::from_utf8(vtt_out).expect("valid utf8 vtt");
    assert_eq!(
        vtt,
        "WEBVTT\n\n1\n00:00:02.000 --> 00:00:05.500\nمرحبا بكم في كادر، كيف الحال؟\n"
    );
}

#[test]
fn test_charset_windows_1252_western_accents_and_smart_quotes() {
    // "Amélie — “Ça marche!” €10" in Windows-1252:
    // é(E9), —(97), “(93), Ç(C7), ”(94), €(80)
    let mut srt_cp1252 = Vec::new();
    srt_cp1252.extend_from_slice(b"1\n00:00:01,000 --> 00:00:03,000\nAm");
    srt_cp1252.push(0xE9);
    srt_cp1252.extend_from_slice(b"lie ");
    srt_cp1252.push(0x97);
    srt_cp1252.push(b' ');
    srt_cp1252.push(0x93);
    srt_cp1252.push(0xC7);
    srt_cp1252.extend_from_slice(b"a marche!");
    srt_cp1252.push(0x94);
    srt_cp1252.push(b' ');
    srt_cp1252.push(0x80);
    srt_cp1252.extend_from_slice(b"10\n");

    let (decoded, kind) = detect_and_decode_bytes(&srt_cp1252, None);
    assert_eq!(kind, DetectedCharset::Windows1252);
    assert!(decoded.contains("Amélie — \u{201C}Ça marche!\u{201D} €10"));
    assert_eq!(decode_subtitle_bytes(&srt_cp1252, Some("fre")), decoded);
}
```

- [ ] **Step 2: Run `cargo test -p kadr-core --test subtitles_test` to verify it fails**

Run: `cargo test -p kadr-core --test subtitles_test`
Expected: FAIL to compile (`unresolved imports: decode_subtitle_bytes, detect_and_decode_bytes, srt_to_webvtt_bytes, DetectedCharset`).

- [ ] **Step 3: Implement `crates/kadr-core/src/subtitles/charset.rs`, update `subtitles.rs`, and add `srt_to_webvtt_bytes` in `transcoder.rs`**

Create `crates/kadr-core/src/subtitles/charset.rs`:

```rust
// crates/kadr-core/src/subtitles/charset.rs
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedCharset {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1256,
    Windows1252,
}

/// Official WHATWG / IANA `windows-1252` mapping for bytes `0x80..=0xFF`.
pub const WINDOWS_1252_HIGH: [char; 128] = [
    '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}',
    '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
    '\u{00A0}', '\u{00A1}', '\u{00A2}', '\u{00A3}', '\u{00A4}', '\u{00A5}', '\u{00A6}', '\u{00A7}',
    '\u{00A8}', '\u{00A9}', '\u{00AA}', '\u{00AB}', '\u{00AC}', '\u{00AD}', '\u{00AE}', '\u{00AF}',
    '\u{00B0}', '\u{00B1}', '\u{00B2}', '\u{00B3}', '\u{00B4}', '\u{00B5}', '\u{00B6}', '\u{00B7}',
    '\u{00B8}', '\u{00B9}', '\u{00BA}', '\u{00BB}', '\u{00BC}', '\u{00BD}', '\u{00BE}', '\u{00BF}',
    '\u{00C0}', '\u{00C1}', '\u{00C2}', '\u{00C3}', '\u{00C4}', '\u{00C5}', '\u{00C6}', '\u{00C7}',
    '\u{00C8}', '\u{00C9}', '\u{00CA}', '\u{00CB}', '\u{00CC}', '\u{00CD}', '\u{00CE}', '\u{00CF}',
    '\u{00D0}', '\u{00D1}', '\u{00D2}', '\u{00D3}', '\u{00D4}', '\u{00D5}', '\u{00D6}', '\u{00D7}',
    '\u{00D8}', '\u{00D9}', '\u{00DA}', '\u{00DB}', '\u{00DC}', '\u{00DD}', '\u{00DE}', '\u{00DF}',
    '\u{00E0}', '\u{00E1}', '\u{00E2}', '\u{00E3}', '\u{00E4}', '\u{00E5}', '\u{00E6}', '\u{00E7}',
    '\u{00E8}', '\u{00E9}', '\u{00EA}', '\u{00EB}', '\u{00EC}', '\u{00ED}', '\u{00EE}', '\u{00EF}',
    '\u{00F0}', '\u{00F1}', '\u{00F2}', '\u{00F3}', '\u{00F4}', '\u{00F5}', '\u{00F6}', '\u{00F7}',
    '\u{00F8}', '\u{00F9}', '\u{00FA}', '\u{00FB}', '\u{00FC}', '\u{00FD}', '\u{00FE}', '\u{00FF}',
];

/// Official WHATWG / IANA `windows-1256` (Arabic) mapping for bytes `0x80..=0xFF`.
pub const WINDOWS_1256_HIGH: [char; 128] = [
    '\u{20AC}', '\u{067E}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0679}', '\u{2039}', '\u{0152}', '\u{0686}', '\u{0698}', '\u{0688}',
    '\u{06AF}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{06A9}', '\u{2122}', '\u{0691}', '\u{203A}', '\u{0153}', '\u{200C}', '\u{200D}', '\u{06BA}',
    '\u{00A0}', '\u{060C}', '\u{00A2}', '\u{00A3}', '\u{00A4}', '\u{00A5}', '\u{00A6}', '\u{00A7}',
    '\u{00A8}', '\u{00A9}', '\u{06BE}', '\u{00AB}', '\u{00AC}', '\u{00AD}', '\u{00AE}', '\u{00AF}',
    '\u{00B0}', '\u{00B1}', '\u{00B2}', '\u{00B3}', '\u{00B4}', '\u{00B5}', '\u{00B6}', '\u{00B7}',
    '\u{00B8}', '\u{00B9}', '\u{061B}', '\u{00BB}', '\u{00BC}', '\u{00BD}', '\u{00BE}', '\u{061F}',
    '\u{06C1}', '\u{0621}', '\u{0622}', '\u{0623}', '\u{0624}', '\u{0625}', '\u{0626}', '\u{0627}',
    '\u{0628}', '\u{0629}', '\u{062A}', '\u{062B}', '\u{062C}', '\u{062D}', '\u{062E}', '\u{062F}',
    '\u{0630}', '\u{0631}', '\u{0632}', '\u{0633}', '\u{0634}', '\u{0635}', '\u{0636}', '\u{00D7}',
    '\u{0637}', '\u{0638}', '\u{0639}', '\u{063A}', '\u{0640}', '\u{0641}', '\u{0642}', '\u{0643}',
    '\u{00E0}', '\u{0644}', '\u{00E2}', '\u{0645}', '\u{0646}', '\u{0647}', '\u{0648}', '\u{00E7}',
    '\u{00E8}', '\u{00E9}', '\u{00EA}', '\u{00EB}', '\u{0649}', '\u{064A}', '\u{00EE}', '\u{00EF}',
    '\u{064B}', '\u{064C}', '\u{064D}', '\u{064E}', '\u{00F4}', '\u{064F}', '\u{0650}', '\u{00F7}',
    '\u{0651}', '\u{00F9}', '\u{0652}', '\u{00FB}', '\u{00FC}', '\u{200E}', '\u{200F}', '\u{06D2}',
];

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let pair_count = bytes.len() / 2;
    let iter = (0..pair_count).map(|i| {
        let b0 = bytes[i * 2];
        let b1 = bytes[i * 2 + 1];
        if little_endian {
            u16::from_le_bytes([b0, b1])
        } else {
            u16::from_be_bytes([b0, b1])
        }
    });
    let mut out = String::with_capacity(pair_count);
    let mut first_char = true;
    for decoded in char::decode_utf16(iter) {
        let ch = decoded.unwrap_or('\u{FFFD}');
        if first_char {
            first_char = false;
            if ch == '\u{FEFF}' {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<DetectedCharset> {
    let sample_len = bytes.len().min(512) & !1;
    if sample_len < 4 {
        return None;
    }
    let pairs = sample_len / 2;
    let mut even_zeros = 0usize;
    let mut odd_zeros = 0usize;
    for i in 0..pairs {
        let b0 = bytes[i * 2];
        let b1 = bytes[i * 2 + 1];
        if b0 == 0 && b1 != 0 {
            even_zeros += 1;
        } else if b1 == 0 && b0 != 0 {
            odd_zeros += 1;
        }
    }
    if odd_zeros * 10 >= pairs * 3 && odd_zeros > even_zeros * 2 {
        Some(DetectedCharset::Utf16Le)
    } else if even_zeros * 10 >= pairs * 3 && even_zeros > odd_zeros * 2 {
        Some(DetectedCharset::Utf16Be)
    } else {
        None
    }
}

#[inline]
fn is_cp1256_arabic_byte(b: u8) -> bool {
    matches!(
        b,
        0x81 | 0x8A
            | 0x8D..=0x90
            | 0x98
            | 0x9A
            | 0x9F
            | 0xA1
            | 0xAA
            | 0xBA
            | 0xBF..=0xD6
            | 0xD8..=0xDF
            | 0xE1
            | 0xE3..=0xE6
            | 0xEC..=0xED
            | 0xF0..=0xF3
            | 0xF5..=0xF6
            | 0xF8
            | 0xFA
            | 0xFF
    )
}

fn classify_hint(hint: &str) -> Option<DetectedCharset> {
    let normalized = hint.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized == "und" || normalized == "unknown" {
        return None;
    }
    match normalized.as_str() {
        "windows-1256" | "cp1256" | "iso-8859-6" | "arabic" => {
            return Some(DetectedCharset::Windows1256);
        }
        "windows-1252" | "cp1252" | "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" => {
            return Some(DetectedCharset::Windows1252);
        }
        _ => {}
    }
    let primary = normalized.split(['-', '_', ';']).next().unwrap_or(&normalized);
    match primary {
        "ar" | "ara" | "arabic" | "fa" | "per" | "fas" | "ur" | "urd" => {
            Some(DetectedCharset::Windows1256)
        }
        "en" | "eng" | "fr" | "fre" | "fra" | "es" | "spa" | "de" | "ger" | "deu" | "it"
        | "ita" | "pt" | "por" | "nl" | "dut" | "nld" | "sv" | "swe" | "da" | "dan" | "no"
        | "nor" | "fi" | "fin" => Some(DetectedCharset::Windows1252),
        _ => None,
    }
}

fn select_single_byte_charset(bytes: &[u8], language_hint: Option<&str>) -> DetectedCharset {
    if let Some(hint) = language_hint.and_then(classify_hint) {
        return hint;
    }

    let sample = &bytes[..bytes.len().min(8192)];
    let mut ascii_alpha = 0usize;
    let mut high_bytes = 0usize;
    let mut arabic_bytes = 0usize;
    let mut adjacent_arabic_pairs = 0usize;
    let mut prev_arabic = false;

    for &b in sample {
        if b.is_ascii_alphabetic() {
            ascii_alpha += 1;
            prev_arabic = false;
        } else if b >= 0x80 {
            high_bytes += 1;
            let is_ar = is_cp1256_arabic_byte(b);
            if is_ar {
                arabic_bytes += 1;
                if prev_arabic {
                    adjacent_arabic_pairs += 1;
                }
            }
            prev_arabic = is_ar;
        } else {
            prev_arabic = false;
        }
    }

    if high_bytes >= 4
        && (adjacent_arabic_pairs * 2 >= high_bytes
            || (arabic_bytes * 4 >= high_bytes * 3 && high_bytes > ascii_alpha))
    {
        DetectedCharset::Windows1256
    } else {
        DetectedCharset::Windows1252
    }
}

fn decode_single_byte(bytes: &[u8], table: &[char; 128]) -> String {
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 2);
    for &b in bytes {
        if b < 0x80 {
            out.push(b as char);
        } else {
            out.push(table[(b - 0x80) as usize]);
        }
    }
    out
}

/// Detects the character encoding of `bytes` and decodes into valid UTF-8.
/// Returns `Cow::Borrowed` with zero allocations when `bytes` is already valid UTF-8.
pub fn detect_and_decode_bytes<'a>(
    bytes: &'a [u8],
    language_hint: Option<&str>,
) -> (Cow<'a, str>, DetectedCharset) {
    // 1. Explicit BOM checks
    if let Some(stripped) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(valid) = std::str::from_utf8(stripped) {
            return (Cow::Borrowed(valid), DetectedCharset::Utf8);
        }
        let charset = select_single_byte_charset(stripped, language_hint);
        let table = match charset {
            DetectedCharset::Windows1256 => &WINDOWS_1256_HIGH,
            _ => &WINDOWS_1252_HIGH,
        };
        return (Cow::Owned(decode_single_byte(stripped, table)), charset);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (Cow::Owned(decode_utf16(rest, true)), DetectedCharset::Utf16Le);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (Cow::Owned(decode_utf16(rest, false)), DetectedCharset::Utf16Be);
    }

    // 2. BOM-less UTF-16 check (must precede UTF-8 because ASCII+NUL bytes are technically valid UTF-8)
    if let Some(utf16_kind) = detect_bomless_utf16(bytes) {
        let le = utf16_kind == DetectedCharset::Utf16Le;
        return (Cow::Owned(decode_utf16(bytes, le)), utf16_kind);
    }

    // 3. Zero-copy UTF-8 fast path
    if let Ok(valid) = std::str::from_utf8(bytes) {
        return (Cow::Borrowed(valid), DetectedCharset::Utf8);
    }

    // 4. Single-byte legacy codepage (Windows-1256 vs Windows-1252)
    let charset = select_single_byte_charset(bytes, language_hint);
    let table = match charset {
        DetectedCharset::Windows1256 => &WINDOWS_1256_HIGH,
        _ => &WINDOWS_1252_HIGH,
    };
    (Cow::Owned(decode_single_byte(bytes, table)), charset)
}

/// Convenience wrapper returning only the decoded UTF-8 `Cow<'a, str>`.
pub fn decode_subtitle_bytes<'a>(bytes: &'a [u8], language_hint: Option<&str>) -> Cow<'a, str> {
    detect_and_decode_bytes(bytes, language_hint).0
}
```

Update `crates/kadr-core/src/subtitles.rs`:
- Add `pub mod charset;` and re-export:
  ```rust
  pub mod charset;
  pub mod transcoder;
  pub use charset::{decode_subtitle_bytes, detect_and_decode_bytes, DetectedCharset};
  pub use transcoder::{srt_to_webvtt, srt_to_webvtt_bytes, srt_to_webvtt_stream};
  ```
- In `SubtitleFormat::from_extension` and `SubtitleFormat::from_str`, change `"ass" => Self::Ass` / `"ass" => Ok(Self::Ass)` to `"ass" | "ssa" => Self::Ass` and `"ass" | "ssa" => Ok(Self::Ass)`.

Update `crates/kadr-core/src/subtitles/transcoder.rs` to add `srt_to_webvtt_bytes`:

```rust
/// Decodes raw SRT bytes (auto-detecting UTF-8, UTF-16LE/BE, Windows-1256, and Windows-1252)
/// and writes valid UTF-8 WebVTT output to `writer`.
pub fn srt_to_webvtt_bytes<W: std::io::Write>(
    bytes: &[u8],
    language_hint: Option<&str>,
    writer: W,
) -> std::io::Result<()> {
    let decoded = super::charset::decode_subtitle_bytes(bytes, language_hint);
    srt_to_webvtt_stream(std::io::Cursor::new(decoded.as_bytes()), writer)
}
```

- [ ] **Step 4: Run `kadr-core` tests and Clippy to verify everything passes**

Run: `cargo test -p kadr-core && cargo clippy -p kadr-core --all-targets -- -D warnings`
Expected: PASS with 0 warnings.

- [ ] **Step 5: Commit Task 1**

```bash
git add crates/kadr-core/src/subtitles.rs crates/kadr-core/src/subtitles/charset.rs crates/kadr-core/src/subtitles/transcoder.rs crates/kadr-core/tests/subtitles_test.rs
git commit -m "feat(core): add pure-Rust subtitle charset decoder, srt_to_webvtt_bytes, and .ssa support"
```

---

### Task 2: `.nfo` & `.ssa` Ingest + `SubtitleDeliveryService` Normalization & `.charset_v2` Cache Stamp (`kadr-ingest` & `kadr-server`)

**Files:**
- Modify: `crates/kadr-ingest/src/sidecars/nfo.rs`
- Modify: `crates/kadr-ingest/src/sidecars/subtitles.rs`
- Modify: `crates/kadr-ingest/tests/sidecar_subtitles_test.rs`
- Modify: `crates/kadr-server/src/subtitles/service.rs`
- Modify: `crates/kadr-server/src/api/subtitle_routes.rs`
- Test: `crates/kadr-server/tests/subtitle_service_test.rs`, `tests/e2e_subtitles_test.rs`

**Interfaces:**
- Consumes: `kadr_core::subtitles::{decode_subtitle_bytes, detect_and_decode_bytes, srt_to_webvtt_bytes, DetectedCharset, SubtitleFormat}`.
- Produces:
  - `parse_nfo` decoding `Windows-1252`, `Windows-1256`, and `UTF-16` `.nfo` files cleanly using optional XML `encoding="..."` header hints.
  - `.ssa` sidecar discovery in `find_subtitles_for_media`.
  - `SubtitleDeliveryService` with `MAX_SUBTITLE_TEXT_BYTES` (`16 * 1024 * 1024`), one-time `<cache_dir>/.charset_v2` stale `<id>.vtt` cache sweep in `with_dirs`, and full UTF-8 normalization across `.srt`, `.vtt`, and `.ass`/`.ssa` (via temporary UTF-8 `.ass` input file when non-UTF-8 or BOM-prefixed).
  - `download_subtitle` in `subtitle_routes.rs` writing normalized UTF-8 `.srt` files on disk.

- [ ] **Step 1: Write failing tests in `nfo.rs`, `sidecar_subtitles_test.rs`, `subtitle_service_test.rs`, and `tests/e2e_subtitles_test.rs`**

1. In `crates/kadr-ingest/src/sidecars/nfo.rs`:
   Replace `test_non_utf8_lossy_graceful_handling` with exact `Windows-1252` (`Amélie`) and `Windows-1256` Arabic `.nfo` assertions:
   ```rust
    #[test]
    fn test_legacy_cp1252_and_cp1256_nfo_decoding() {
        // 1. Windows-1252 / Latin-1: 0xE9 == 'é'
        let mut latin_bytes = Vec::new();
        latin_bytes.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><movie><title>Am");
        latin_bytes.push(0xE9);
        latin_bytes.extend_from_slice(b"lie</title></movie>");

        let mut latin_file = NamedTempFile::new().unwrap();
        latin_file.write_all(&latin_bytes).unwrap();
        let latin_nfo = parse_nfo(latin_file.path()).unwrap().expect("should parse cp1252");
        assert_eq!(latin_nfo.title.as_deref(), Some("Amélie"));

        // 2. Windows-1256 Arabic: "باب الحديد" -> ب(C8) ا(C7) ب(C8) ' ' ا(C7) ل(E1) ح(CD) د(CF) ي(ED) د(CF)
        let mut ar_bytes = Vec::new();
        ar_bytes.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"windows-1256\"?><movie><title>");
        ar_bytes.extend_from_slice(&[0xC8, 0xC7, 0xC8, b' ', 0xC7, 0xE1, 0xCD, 0xCF, 0xED, 0xCF]);
        ar_bytes.extend_from_slice(b"</title></movie>");

        let mut ar_file = NamedTempFile::new().unwrap();
        ar_file.write_all(&ar_bytes).unwrap();
        let ar_nfo = parse_nfo(ar_file.path()).unwrap().expect("should parse cp1256");
        assert_eq!(ar_nfo.title.as_deref(), Some("باب الحديد"));
    }
   ```

2. In `crates/kadr-ingest/tests/sidecar_subtitles_test.rs`, add a test verifying `.ssa` sidecar discovery (`Movie.ara.ssa` $\to$ `format: SubtitleFormat::Ass`, `language: "ara"`, `title: Some("Arabic")`).

3. In `crates/kadr-server/tests/subtitle_service_test.rs`, append tests covering:
   - `test_windows_1256_srt_utf16_srt_and_cp1252_vtt_sidecar_normalization`: creates a `Windows-1256` `.srt` track (`language: "ara"`), a `UTF-16LE` `.srt` track (`language: "eng"`), and a `Windows-1252` `.vtt` track (`language: "fre"`), calls `get_webvtt_path`, and asserts the cached `.vtt` files are valid UTF-8 containing exact `"مرحبا بكم"`, `"UTF-16 Cue"`, and `"Amélie"` strings with zero `\u{FFFD}`.
   - `test_charset_v2_stamp_purges_pre_existing_stale_vtt_cache_once`: writes `<cache_dir>/42.vtt` containing `"WEBVTT\n\n\u{FFFD}\u{FFFD}\n"` *before* constructing `SubtitleDeliveryService::new(cache_dir)`, verifies `42.vtt` is deleted and `.charset_v2` is created upon construction, and verifies a second `SubtitleDeliveryService::new(cache_dir)` preserves valid `42.vtt` files once `.charset_v2` exists.
   - `test_oversized_subtitle_file_rejected_above_16_mib`: creates a sparse/16 MiB + 1 byte `.srt` file via `file.set_len(16 * 1024 * 1024 + 1)` and asserts `get_webvtt_path` returns `Err(SubtitleServiceError::ExtractionFailed(_))`.
   - `test_windows_1256_ass_sidecar_normalizes_to_utf8_before_ffmpeg` (guarded smoothly if `ffmpeg` is absent, though CI installs `ffmpeg`): writes a minimal valid `[Script Info]` / `[Events]` `.ass` file encoded in `Windows-1256` containing `"كادر"` (`[0xDF, 0xC7, 0xCF, 0xD1]`), runs `get_webvtt_path`, asserts the output WebVTT contains `"كادر"`, and asserts no `.utf8_input.` temp files remain in `cache_dir`.

- [ ] **Step 2: Run targeted tests to verify they fail**

Run: `cargo test -p kadr-ingest && cargo test -p kadr-server --test subtitle_service_test`
Expected: FAIL (`Amélie` lost to `Amlie`, `.charset_v2` not created, `Windows-1256` `.srt` produces `\u{FFFD}`).

- [ ] **Step 3: Implement `.nfo` decoding, `.ssa` sidecar keyword, `SubtitleDeliveryService` normalization + `.charset_v2` stamp, and `download_subtitle` UTF-8 normalization**

1. In `crates/kadr-ingest/src/sidecars/nfo.rs`:
   Add helper `extract_xml_encoding_hint(bytes: &[u8]) -> Option<String>` scanning the leading `<?xml ... ?>` header (up to 256 bytes) case-insensitively for `encoding="..."` or `encoding='...'`, and replace `let content = String::from_utf8_lossy(&bytes);` with:
   ```rust
   let hint = extract_xml_encoding_hint(&bytes);
   let content = kadr_core::subtitles::decode_subtitle_bytes(&bytes, hint.as_deref());
   ```
   Also inside `Event::CData(e)`, `e` is already sliced from `&str` UTF-8 input so `String::from_utf8_lossy(&e)` continues to receive valid UTF-8 bytes.

2. In `crates/kadr-ingest/src/sidecars/subtitles.rs`:
   Add `| "ssa"` to `is_non_language_keyword`.

3. In `crates/kadr-server/src/subtitles/service.rs`:
   - Add constants:
     ```rust
     pub const MAX_SUBTITLE_TEXT_BYTES: u64 = 16 * 1024 * 1024;
     const CHARSET_CACHE_STAMP: &str = ".charset_v2";
     ```
   - Add `ensure_charset_cache_stamp(cache_dir: &Path)` called inside `SubtitleDeliveryService::with_dirs`:
     ```rust
     fn ensure_charset_cache_stamp(cache_dir: &Path) {
         let stamp_path = cache_dir.join(CHARSET_CACHE_STAMP);
         if stamp_path.exists() {
             return;
         }
         if let Ok(entries) = std::fs::read_dir(cache_dir) {
             for entry in entries.flatten() {
                 let path = entry.path();
                 let is_numeric_vtt = path.is_file()
                     && path.extension().and_then(|e| e.to_str()) == Some("vtt")
                     && path
                         .file_stem()
                         .and_then(|s| s.to_str())
                         .is_some_and(|stem| !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()));
                 if is_numeric_vtt {
                     let _ = std::fs::remove_file(&path);
                 }
             }
         }
         let _ = std::fs::write(stamp_path, b"v2\n");
     }
     ```
   - Add `async fn read_bounded_subtitle_bytes(source_path: &Path) -> Result<Vec<u8>, SubtitleServiceError>` checking `tokio::fs::metadata(source_path).await`:
     - Map `NotFound` IO error to `SubtitleServiceError::SourceFileNotFound`.
     - If `meta.len() > MAX_SUBTITLE_TEXT_BYTES`, return `Err(SubtitleServiceError::ExtractionFailed("Subtitle file exceeds 16 MiB limit".to_string()))`.
     - Return `Ok(tokio::fs::read(source_path).await?)`.
   - In `get_webvtt_path_locked` for Case 2 (Sidecar or Downloaded):
     - Call `let raw_bytes = Self::read_bounded_subtitle_bytes(source_path).await?;`.
     - **Subcase 2a (`track.format == SubtitleFormat::Ass`)**:
       ```rust
       let (decoded, charset) = kadr_core::subtitles::detect_and_decode_bytes(
           &raw_bytes,
           Some(&track.language),
       );
       let has_utf8_bom = raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
       let temp_ass_path = if charset == kadr_core::subtitles::DetectedCharset::Utf8 && !has_utf8_bom {
           None
       } else {
           let p = self.cache_dir.join(format!(
               "{}.utf8_input.{}.ass",
               subtitle_id,
               uuid::Uuid::new_v4()
           ));
           tokio::fs::write(&p, decoded.as_bytes()).await?;
           Some(p)
       };
       let input_path: &Path = temp_ass_path.as_deref().unwrap_or(source_path);
       let args: &[&std::ffi::OsStr] = &[
           std::ffi::OsStr::new("-nostdin"),
           std::ffi::OsStr::new("-y"),
           std::ffi::OsStr::new("-v"),
           std::ffi::OsStr::new("error"),
           std::ffi::OsStr::new("-i"),
           input_path.as_os_str(),
           std::ffi::OsStr::new("-c:s"),
           std::ffi::OsStr::new("webvtt"),
           std::ffi::OsStr::new("-f"),
           std::ffi::OsStr::new("webvtt"),
       ];
       let res = self.execute_ffmpeg_to_webvtt(args, subtitle_id, cached_path).await;
       if let Some(ref p) = temp_ass_path {
           let _ = tokio::fs::remove_file(p).await;
       }
       return res;
       ```
     - **Subcase 2b (`.vtt` and `.srt`)**:
       ```rust
       let tmp_path = self
           .cache_dir
           .join(format!("{}.vtt.tmp.{}", subtitle_id, uuid::Uuid::new_v4()));
       let tmp_path_clone = tmp_path.clone();
       let format = track.format;
       let language = track.language.clone();

       let spawn_res = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
           use std::io::Write;

           let decoded = kadr_core::subtitles::decode_subtitle_bytes(&raw_bytes, Some(&language));
           let dst_file = std::fs::File::create(&tmp_path_clone)?;
           let mut writer = std::io::BufWriter::new(dst_file);

           if format == SubtitleFormat::Vtt {
               let trimmed_leading = decoded.trim_start();
               if trimmed_leading.starts_with("WEBVTT") {
                   writer.write_all(decoded.as_bytes())?;
                   writer.flush()?;
                   return Ok(());
               }
           }

           kadr_core::subtitles::srt_to_webvtt_stream(
               std::io::Cursor::new(decoded.as_bytes()),
               &mut writer,
           )?;
           writer.flush()?;
           Ok(())
       })
       .await;
       ```

4. In `crates/kadr-server/src/api/subtitle_routes.rs` (`download_subtitle` around line 407):
   Normalize downloaded bytes to UTF-8 before saving `<data_dir>/subtitles/{item_id}/{file_id}.srt`:
   ```rust
   let normalized_srt = kadr_core::subtitles::decode_subtitle_bytes(&bytes, Some(&body.language));
   tokio::fs::write(&target_file_path, normalized_srt.as_bytes())
   ```

- [ ] **Step 4: Run `kadr-ingest` and `kadr-server` subtitle test suites + Clippy**

Run: `cargo test -p kadr-ingest && cargo test -p kadr-server --test subtitle_service_test --test subtitle_routes_test --test e2e_subtitles_test && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS with 0 warnings.

- [ ] **Step 5: Commit Task 2**

```bash
git add crates/kadr-ingest/src/sidecars/nfo.rs crates/kadr-ingest/src/sidecars/subtitles.rs crates/kadr-ingest/tests/sidecar_subtitles_test.rs crates/kadr-server/src/subtitles/service.rs crates/kadr-server/src/api/subtitle_routes.rs crates/kadr-server/tests/subtitle_service_test.rs
git commit -m "feat(subtitles,ingest): normalize legacy charsets across .srt/.vtt/.ass/.nfo and self-heal cache"
```

---

### Task 3: Cue Timing Composition (`syncCueOffsets`) & Subtitles Popover Sync Controls (`useHlsPlayback.ts` & `PlayerControls.tsx`)

**Files:**
- Modify: `web/src/player/useHlsPlayback.ts`
- Modify: `web/src/player/useHlsPlayback.test.tsx`
- Modify: `web/src/components/player/PlayerControls.tsx`
- Modify: `web/src/components/player/PlayerControls.test.tsx`

**Interfaces:**
- Consumes: Existing `OffsetAnnotatedCue` (`__kadrOrigStart`, `__kadrOrigEnd`) in `web/src/player/useHlsPlayback.ts`.
- Produces:
  - `SUBTITLE_OFFSET_MIN_SECONDS = -5.0`, `SUBTITLE_OFFSET_MAX_SECONDS = 5.0`, `SUBTITLE_OFFSET_STEP_SECONDS = 0.05`
  - `clampSubtitleOffset(seconds: number): number`
  - `formatSubtitleOffset(seconds: number): string` (`"0.00s"`, `"+0.25s"`, `"-1.20s"`)
  - `syncCueOffsets(video: HTMLVideoElement | null, timeOffset: number, subtitleOffsetSeconds?: number): void`
  - `PlayerControlsProps.subtitleOffsetSeconds?: number` & `PlayerControlsProps.onSubtitleOffsetChange?: (offsetSeconds: number) => void`

- [ ] **Step 1: Write failing Vitest tests in `useHlsPlayback.test.tsx` and `PlayerControls.test.tsx`**

1. In `web/src/player/useHlsPlayback.test.tsx`, import `clampSubtitleOffset`, `formatSubtitleOffset`, `SUBTITLE_OFFSET_MIN_SECONDS`, `SUBTITLE_OFFSET_MAX_SECONDS`, `SUBTITLE_OFFSET_STEP_SECONDS` and add tests:
   - `clampSubtitleOffset` & `formatSubtitleOffset`: clamps `[-5.0, +5.0]`, quantizes `0.15000000000000002 -> 0.15`, normalizes `-0 -> 0`, handles `NaN`/`Infinity -> 0`, formats `0 -> "0.00s"`, `0.25 -> "+0.25s"`, `-1.5 -> "-1.50s"`.
   - `syncCueOffsets` with `subtitleOffsetSeconds`:
     - Positive offset (`+0.50s`) delays `10..12` to `10.5..12.5` without mutating `__kadrOrigStart`/`__kadrOrigEnd`.
     - Composes additively with HLS `timeOffset` (`timeOffset = 100`, `subtitleOffsetSeconds = -0.25` shifts `110..112` to `9.75..11.75`).
     - Clamps negative resulting timestamps (`orig 0.2..0.4` with `-0.5s` $\to$ `0..0`) while preserving `startTime <= endTime` on strict `VTTCue`-like setters (`Object.defineProperty` throwing if `startTime > endTime`), and restores `0.2..0.4` losslessly when `subtitleOffsetSeconds` returns to `0`.

2. In `web/src/components/player/PlayerControls.test.tsx`, add tests verifying:
   - When `activeSubtitleId === null` (`Off`), the Sync Offset section is not rendered in the Subtitles popover.
   - When `activeSubtitleId !== null` and `onSubtitleOffsetChange` is provided, opening the Subtitles popover renders `Sync Offset`, `data-testid="subtitle-offset-value"` (`0.00s`), `Advance subtitles 50ms` (`-50ms`), `Subtitle sync offset` range slider, and `Delay subtitles 50ms` (`+50ms`), with `Reset subtitle offset` hidden when offset is `0` and visible when non-zero.
   - Clicking `-50ms`, `+50ms`, changing the slider, and clicking `Reset` invoke `onSubtitleOffsetChange` with `-0.05`, `0.05`, slider value, and `0`; `-50ms` is disabled at `-5` and `+50ms` is disabled at `5`; pressing `ArrowLeft` / `ArrowRight` on the slider stops propagation to parent keydown listeners.

- [ ] **Step 2: Run targeted Vitest files to verify they fail**

Run: `cd web && npx vitest run src/player/useHlsPlayback.test.tsx src/components/player/PlayerControls.test.tsx`
Expected: FAIL (`clampSubtitleOffset` / `formatSubtitleOffset` undefined; Sync Offset controls missing).

- [ ] **Step 3: Implement `clampSubtitleOffset`, `formatSubtitleOffset`, 3-arg `syncCueOffsets`, and `PlayerControls` Sync Offset UI**

1. In `web/src/player/useHlsPlayback.ts`:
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
     const quantized =
       Math.round(clamped / SUBTITLE_OFFSET_STEP_SECONDS) *
       SUBTITLE_OFFSET_STEP_SECONDS;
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
   ): void {
     if (!video || !video.textTracks) return;
     const effectiveHlsOffset = timeOffset > 0 ? timeOffset : 0;
     const effectiveSubOffset = clampSubtitleOffset(subtitleOffsetSeconds);
     const shift = effectiveSubOffset - effectiveHlsOffset;
     const tracks = video.textTracks;
     for (let i = 0; i < tracks.length; i++) {
       const cues = tracks[i]?.cues;
       if (!cues) continue;
       for (let j = 0; j < cues.length; j++) {
         const cue = cues[j] as unknown as OffsetAnnotatedCue;
         if (cue.__kadrOrigStart === undefined) {
           cue.__kadrOrigStart = cue.startTime;
         }
         if (cue.__kadrOrigEnd === undefined) {
           cue.__kadrOrigEnd = cue.endTime;
         }
         const nextStart = Math.max(0, cue.__kadrOrigStart + shift);
         const nextEnd = Math.max(0, cue.__kadrOrigEnd + shift);

         // Preserve startTime <= endTime invariant across intermediate mutations on strict VTTCue implementations
         if (nextStart > cue.endTime) {
           cue.endTime = nextEnd;
           cue.startTime = nextStart;
         } else {
           cue.startTime = nextStart;
           cue.endTime = nextEnd;
         }
       }
     }
   }
   ```

2. In `web/src/components/player/PlayerControls.tsx`:
   - Import `clampSubtitleOffset`, `formatSubtitleOffset`, `SUBTITLE_OFFSET_MIN_SECONDS`, `SUBTITLE_OFFSET_MAX_SECONDS`, `SUBTITLE_OFFSET_STEP_SECONDS` from `../../player/useHlsPlayback` and `RotateCcw` from `lucide-react`.
   - Add optional props `subtitleOffsetSeconds = 0` and `onSubtitleOffsetChange` to `PlayerControlsProps`.
   - Inside the Subtitles `list` popover (`popoverView === 'list'`), right below the track list (`{subtitles.length > 0 && (...)}`) and above `{subtitles.length > 0 && (<button ...>+ Search & Download Online</button>)}`, render when `activeSubtitleId !== null && onSubtitleOffsetChange`:
     ```tsx
     {activeSubtitleId !== null && onSubtitleOffsetChange && (
       <div
         data-testid="subtitle-sync-section"
         className="mt-2.5 pt-2.5 border-t border-border-subtle space-y-2 px-1"
       >
         <div className="flex items-center justify-between gap-2">
           <span className="text-[11px] font-semibold uppercase tracking-wider text-muted">
             Sync Offset
           </span>
           <div className="flex items-center gap-1.5">
             <span
               data-testid="subtitle-offset-value"
               className={`px-1.5 py-0.5 rounded text-[11px] font-mono border ${
                 clampSubtitleOffset(subtitleOffsetSeconds) !== 0
                   ? 'bg-accent/15 text-accent border-accent/30 font-semibold'
                   : 'bg-canvas/80 text-muted border-border-subtle'
               }`}
             >
               {formatSubtitleOffset(subtitleOffsetSeconds)}
             </span>
             {clampSubtitleOffset(subtitleOffsetSeconds) !== 0 && (
               <button
                 type="button"
                 aria-label="Reset subtitle offset"
                 onClick={() => onSubtitleOffsetChange(0)}
                 className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[11px] font-medium text-muted hover:text-white hover:bg-panel-hover transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
               >
                 <RotateCcw className="w-3 h-3" aria-hidden="true" />
                 <span>Reset</span>
               </button>
             )}
           </div>
         </div>

         <div className="flex items-center gap-2">
           <button
             type="button"
             aria-label="Advance subtitles 50ms"
             disabled={clampSubtitleOffset(subtitleOffsetSeconds) <= SUBTITLE_OFFSET_MIN_SECONDS}
             onClick={() =>
               onSubtitleOffsetChange(
                 clampSubtitleOffset(subtitleOffsetSeconds - SUBTITLE_OFFSET_STEP_SECONDS)
               )
             }
             className="px-2 py-1 rounded-lg bg-canvas/90 hover:bg-panel-hover disabled:opacity-40 disabled:cursor-not-allowed border border-border-subtle font-mono text-[11px] text-text-main transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
           >
             -50ms
           </button>
           <input
             type="range"
             aria-label="Subtitle sync offset"
             min={SUBTITLE_OFFSET_MIN_SECONDS}
             max={SUBTITLE_OFFSET_MAX_SECONDS}
             step={SUBTITLE_OFFSET_STEP_SECONDS}
             value={clampSubtitleOffset(subtitleOffsetSeconds)}
             onChange={(e) =>
               onSubtitleOffsetChange(clampSubtitleOffset(Number(e.target.value)))
             }
             onKeyDown={(e) => {
               if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
                 e.stopPropagation();
               }
             }}
             className="flex-1 accent-accent cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none rounded"
           />
           <button
             type="button"
             aria-label="Delay subtitles 50ms"
             disabled={clampSubtitleOffset(subtitleOffsetSeconds) >= SUBTITLE_OFFSET_MAX_SECONDS}
             onClick={() =>
               onSubtitleOffsetChange(
                 clampSubtitleOffset(subtitleOffsetSeconds + SUBTITLE_OFFSET_STEP_SECONDS)
               )
             }
             className="px-2 py-1 rounded-lg bg-canvas/90 hover:bg-panel-hover disabled:opacity-40 disabled:cursor-not-allowed border border-border-subtle font-mono text-[11px] text-text-main transition-colors cursor-pointer focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none"
           >
             +50ms
           </button>
         </div>
       </div>
     )}
     ```

- [ ] **Step 4: Run targeted Vitest suites to verify they pass**

Run: `cd web && npx vitest run src/player/useHlsPlayback.test.tsx src/components/player/PlayerControls.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit Task 3**

```bash
git add web/src/player/useHlsPlayback.ts web/src/player/useHlsPlayback.test.tsx web/src/components/player/PlayerControls.tsx web/src/components/player/PlayerControls.test.tsx
git commit -m "feat(web): add subtitle sync offset cue composition and popover controls"
```

---

### Task 4: `CinemaPlayer` Live Offset Wiring, `G`/`H` Hotkeys & Documentation (`CinemaPlayer.tsx` & `docs/`)

**Files:**
- Modify: `web/src/components/player/CinemaPlayer.tsx`
- Modify: `web/src/components/player/CinemaPlayer.test.tsx`
- Modify: `README.md`
- Modify: `docs/CLIENT_GUIDE.md`

**Interfaces:**
- Consumes: `clampSubtitleOffset`, `SUBTITLE_OFFSET_STEP_SECONDS`, `syncCueOffsets` from `web/src/player/useHlsPlayback.ts` and `subtitleOffsetSeconds` / `onSubtitleOffsetChange` on `PlayerControls`.
- Produces: End-to-end live subtitle sync offset in `CinemaPlayer` (`G` = `-50ms`, `H` = `+50ms`, Subtitles popover slider/steppers/Reset, `<track onLoad>` sync, and automatic reset to `0` on `itemId` change) plus updated documentation in `README.md` and `docs/CLIENT_GUIDE.md`.

- [ ] **Step 1: Write failing integration tests in `web/src/components/player/CinemaPlayer.test.tsx`**

Append tests to `web/src/components/player/CinemaPlayer.test.tsx` verifying:
1. Active subtitle track cues are shifted live via `G` (`-50ms`) and `H` (`+50ms`) keyboard shortcuts and via the Subtitles popover `+50ms` / `-50ms` / `Reset` buttons, and `<track onLoad>` applies a non-zero `subtitleOffsetSeconds` to newly loaded cues.
2. When `activeSubtitleId === null` (`Off`), pressing `G` or `H` does not shift `subtitleOffsetSeconds`.
3. Switching `itemId` (`rerender(<CinemaPlayer itemId={20} ... />)`) resets `subtitleOffsetSeconds` back to `0.00s`.

- [ ] **Step 2: Run `CinemaPlayer.test.tsx` to verify the new test fails**

Run: `cd web && npx vitest run src/components/player/CinemaPlayer.test.tsx`
Expected: FAIL (`subtitle-offset-value` / `G` & `H` hotkeys not wired in `CinemaPlayer.tsx`).

- [ ] **Step 3: Wire `subtitleOffsetSeconds` & `G`/`H` hotkeys in `CinemaPlayer.tsx` and update `README.md` & `docs/CLIENT_GUIDE.md`**

1. In `web/src/components/player/CinemaPlayer.tsx`:
   - Import `clampSubtitleOffset` and `SUBTITLE_OFFSET_STEP_SECONDS` from `../../player/useHlsPlayback`.
   - Add state: `const [subtitleOffsetSeconds, setSubtitleOffsetSeconds] = useState<number>(0);`.
   - Inside `useEffect([itemId])` (around line 240), add `setSubtitleOffsetSeconds(0);`.
   - Update the subtitle sync `useEffect` (around line 390):
     ```tsx
     syncCueOffsets(videoRef.current, timeOffset, subtitleOffsetSeconds);
     ```
     with dependency array `[activeSubtitleId, subtitles, timeOffset, subtitleOffsetSeconds]`.
   - Update `<track onLoad>` (around line 678):
     ```tsx
     onLoad={() => syncCueOffsets(videoRef.current, timeOffset, subtitleOffsetSeconds)}
     ```
   - Inside `handleKeyDown` (around line 525, guarding `!e.ctrlKey && !e.metaKey && !e.altKey`):
     ```tsx
     case 'g':
     case 'G':
       if (!e.ctrlKey && !e.metaKey && !e.altKey && activeSubtitleId !== null) {
         e.preventDefault();
         setSubtitleOffsetSeconds((prev) =>
           clampSubtitleOffset(prev - SUBTITLE_OFFSET_STEP_SECONDS)
         );
       }
       break;
     case 'h':
     case 'H':
       if (!e.ctrlKey && !e.metaKey && !e.altKey && activeSubtitleId !== null) {
         e.preventDefault();
         setSubtitleOffsetSeconds((prev) =>
           clampSubtitleOffset(prev + SUBTITLE_OFFSET_STEP_SECONDS)
         );
       }
       break;
     ```
     (Include `activeSubtitleId` in the `keydown` `useEffect` dependency array.)
   - Pass `subtitleOffsetSeconds={subtitleOffsetSeconds}` and `onSubtitleOffsetChange={setSubtitleOffsetSeconds}` into `<PlayerControls />`.

2. Update `README.md` (Subtitles & Cinema Player bullets) and `docs/CLIENT_GUIDE.md` (Section `7.1` / `7.2` WebVTT Subtitle Streaming & Charset Normalization):
   - Document pure-Rust automatic charset normalization (`UTF-8`, `UTF-16LE/BE`, `Windows-1256` Arabic, `Windows-1252` / `ISO-8859-1`) across `.srt`, `.vtt`, `.ass`/`.ssa`, and `.nfo` sidecars/downloads.
   - Document Web `CinemaPlayer` live subtitle sync offset (`±5.0s` in `50ms` steps in the Subtitles popover plus `G` / `H` hotkeys).

- [ ] **Step 4: Run full frontend & Rust verification suites**

Run:
```bash
(cd web && npm test -- --run --maxWorkers=2 && npm run build) && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
Expected: All Vitest suites, production Vite bundle, `rustfmt`, `clippy`, and all workspace Rust test suites pass with exit code `0`.

- [ ] **Step 5: Commit Task 4**

```bash
git add web/src/components/player/CinemaPlayer.tsx web/src/components/player/CinemaPlayer.test.tsx README.md docs/CLIENT_GUIDE.md
git commit -m "feat(player,docs): wire live subtitle sync offset, G/H hotkeys, and charset docs"
```
