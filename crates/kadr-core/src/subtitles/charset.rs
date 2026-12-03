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
    let primary = normalized
        .split(['-', '_', ';'])
        .next()
        .unwrap_or(&normalized);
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
        return (
            Cow::Owned(decode_utf16(rest, true)),
            DetectedCharset::Utf16Le,
        );
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (
            Cow::Owned(decode_utf16(rest, false)),
            DetectedCharset::Utf16Be,
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_utf16_edge_cases() {
        // Empty and single-byte truncated slices after BOM
        assert_eq!(decode_utf16(&[], true), "");
        assert_eq!(decode_utf16(&[0x41], true), "");

        // Trailing unpaired high surrogate at EOF -> U+FFFD
        let trailing_high = [0x41, 0x00, 0x3C, 0xD8];
        assert_eq!(decode_utf16(&trailing_high, true), "A\u{FFFD}");

        // Leading unpaired low surrogate + odd trailing byte -> U+FFFD + valid char
        let leading_low_and_odd = [0xDF, 0xAC, 0x00, 0x5A, 0x99];
        assert_eq!(decode_utf16(&leading_low_and_odd, false), "\u{FFFD}Z");
    }

    #[test]
    fn test_utf8_bom_with_legacy_bytes_falls_back_cleanly() {
        let bytes = [0xEF, 0xBB, 0xBF, b'C', b'a', b'f', 0xE9];
        let (decoded, kind) = detect_and_decode_bytes(&bytes, Some("windows-1252"));
        assert_eq!(kind, DetectedCharset::Windows1252);
        assert_eq!(decoded, "Café");
    }

    #[test]
    fn test_undefined_cp1252_c1_slots_map_to_replacement_char() {
        let bytes = [0x81, 0x8D, 0x8F, 0x90, 0x9D];
        let (decoded, kind) = detect_and_decode_bytes(&bytes, Some("cp1252"));
        assert_eq!(kind, DetectedCharset::Windows1252);
        assert_eq!(decoded, "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}");
    }
}
