// crates/kadr-core/tests/subtitles_test.rs
use std::borrow::Cow;

use kadr_core::subtitles::{
    decode_subtitle_bytes, detect_and_decode_bytes, srt_to_webvtt, srt_to_webvtt_bytes,
    DetectedCharset, OnlineSubtitleMatch, SubtitleFormat, SubtitleProvider, SubtitleSource,
    SubtitleTrack,
};

#[test]
fn test_srt_to_webvtt_header_and_empty_input() {
    assert_eq!(srt_to_webvtt(""), "WEBVTT\n");
    assert_eq!(srt_to_webvtt("   \n\r\n\t  "), "WEBVTT\n");
    assert_eq!(srt_to_webvtt("\u{FEFF}"), "WEBVTT\n");
    assert_eq!(srt_to_webvtt("\u{FEFF}   \n  "), "WEBVTT\n");
}

#[test]
fn test_srt_to_webvtt_timestamp_normalization() {
    let srt = "1\n00:01:23,456 --> 00:01:25,789\nHello world\n";
    let vtt = srt_to_webvtt(srt);

    assert!(vtt.starts_with("WEBVTT\n\n"));
    assert!(vtt.contains("00:01:23.456 --> 00:01:25.789"));
    assert_eq!(
        vtt,
        "WEBVTT\n\n1\n00:01:23.456 --> 00:01:25.789\nHello world\n"
    );
}

#[test]
fn test_srt_to_webvtt_utf8_bom_removal() {
    let srt = "\u{FEFF}1\n00:00:01,000 --> 00:00:02,000\nBOM test\n";
    let vtt = srt_to_webvtt(srt);

    assert!(!vtt.contains('\u{FEFF}'));
    assert_eq!(
        vtt,
        "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.000\nBOM test\n"
    );
}

#[test]
fn test_srt_to_webvtt_formatting_tags() {
    let srt = "1\n00:00:01,000 --> 00:00:03,000\n<i>Italic</i> and <b>Bold</b> and <u>Underline</u>\n<font color=\"#ff0000\">Colored</font> {\\an8}Top text\n";
    let vtt = srt_to_webvtt(srt);

    assert!(vtt.contains("<i>Italic</i> and <b>Bold</b> and <u>Underline</u>"));
    assert!(vtt.contains("Colored Top text"));
    assert!(!vtt.contains("<font"));
    assert!(!vtt.contains("</font>"));
    assert!(!vtt.contains("{\\an8}"));
}

#[test]
fn test_srt_to_webvtt_multiline_cues_and_normalization() {
    let srt = "\r\n1\r\n00:00:01,234 --> 00:00:03,456\r\nLine 1\r\nLine 2\r\nLine 3\r\n\r\n\r\n2\r\n00:00:05,000 --> 00:00:07,000\r\nSecond cue line\r\n\r\n\r\n";
    let vtt = srt_to_webvtt(srt);

    let expected = "WEBVTT\n\n1\n00:00:01.234 --> 00:00:03.456\nLine 1\nLine 2\nLine 3\n\n2\n00:00:05.000 --> 00:00:07.000\nSecond cue line\n";
    assert_eq!(vtt, expected);
}

#[test]
fn test_srt_to_webvtt_without_sequence_numbers() {
    let srt = "00:00:01,000 --> 00:00:02,000\nNo sequence number cue\n";
    let vtt = srt_to_webvtt(srt);

    assert_eq!(
        vtt,
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nNo sequence number cue\n"
    );
}

#[test]
fn test_subtitle_source_serialization_roundtrip() {
    for (source, expected_json) in [
        (SubtitleSource::Sidecar, "\"sidecar\""),
        (SubtitleSource::Embedded, "\"embedded\""),
        (SubtitleSource::Downloaded, "\"downloaded\""),
    ] {
        let serialized = serde_json::to_string(&source).expect("serialize source");
        assert_eq!(serialized, expected_json);
        let deserialized: SubtitleSource =
            serde_json::from_str(&serialized).expect("deserialize source");
        assert_eq!(deserialized, source);
    }
}

#[test]
fn test_subtitle_format_serialization_roundtrip() {
    for (format, expected_json) in [
        (SubtitleFormat::Srt, "\"srt\""),
        (SubtitleFormat::Vtt, "\"vtt\""),
        (SubtitleFormat::Ass, "\"ass\""),
        (SubtitleFormat::Sub, "\"sub\""),
        (SubtitleFormat::Unknown, "\"unknown\""),
    ] {
        let serialized = serde_json::to_string(&format).expect("serialize format");
        assert_eq!(serialized, expected_json);
        let deserialized: SubtitleFormat =
            serde_json::from_str(&serialized).expect("deserialize format");
        assert_eq!(deserialized, format);
    }
}

#[test]
fn test_subtitle_track_serialization_roundtrip() {
    let track = SubtitleTrack {
        id: 101,
        media_item_id: 42,
        source: SubtitleSource::Sidecar,
        language: "ara".to_string(),
        title: Some("Arabic Full".to_string()),
        format: SubtitleFormat::Srt,
        file_path: Some("/media/movies/Cairo Station (1958).ara.srt".to_string()),
        stream_index: None,
        is_default: true,
        is_forced: false,
        created_at: 1700000000,
    };

    let serialized = serde_json::to_string(&track).expect("serialize track");
    let deserialized: SubtitleTrack = serde_json::from_str(&serialized).expect("deserialize track");
    assert_eq!(track, deserialized);

    // Verify embedded track with stream index
    let embedded_track = SubtitleTrack {
        id: 102,
        media_item_id: 42,
        source: SubtitleSource::Embedded,
        language: "eng".to_string(),
        title: Some("English [SDH]".to_string()),
        format: SubtitleFormat::Vtt,
        file_path: None,
        stream_index: Some(2),
        is_default: false,
        is_forced: false,
        created_at: 1700000001,
    };

    let serialized = serde_json::to_string(&embedded_track).expect("serialize track");
    let deserialized: SubtitleTrack = serde_json::from_str(&serialized).expect("deserialize track");
    assert_eq!(embedded_track, deserialized);
}

#[test]
fn test_online_subtitle_match_serialization_roundtrip() {
    let match_item = OnlineSubtitleMatch {
        id: "opensubtitles_12345".to_string(),
        provider: SubtitleProvider::Opensubtitles,
        language: "ar".to_string(),
        release_name: Some("Cairo.Station.1958.1080p.BluRay.x264".to_string()),
        hearing_impaired: false,
        format: "srt".to_string(),
        download_count: 5432,
        rating: Some(4.85),
    };

    let serialized = serde_json::to_string(&match_item).expect("serialize match");
    let deserialized: OnlineSubtitleMatch =
        serde_json::from_str(&serialized).expect("deserialize match");
    assert_eq!(match_item, deserialized);
}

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
fn test_charset_utf16_truncated_odd_length_and_unpaired_surrogates() {
    // 1. Truncated odd-length UTF-16LE with BOM: trailing single byte is safely ignored without panic
    let mut odd_le = vec![0xFF, 0xFE];
    for unit in "Hi!".encode_utf16() {
        odd_le.extend_from_slice(&unit.to_le_bytes());
    }
    odd_le.push(0xAB); // dangling trailing byte
    let (decoded_odd_le, kind_odd_le) = detect_and_decode_bytes(&odd_le, None);
    assert_eq!(kind_odd_le, DetectedCharset::Utf16Le);
    assert_eq!(decoded_odd_le, "Hi!");

    // 2. Truncated odd-length BOM-less UTF-16BE
    let mut odd_bomless_be = Vec::new();
    for unit in "1\n00:00:01,000\n".encode_utf16() {
        odd_bomless_be.extend_from_slice(&unit.to_be_bytes());
    }
    odd_bomless_be.push(0x00); // dangling trailing byte
    let (decoded_odd_be, kind_odd_be) = detect_and_decode_bytes(&odd_bomless_be, None);
    assert_eq!(kind_odd_be, DetectedCharset::Utf16Be);
    assert_eq!(decoded_odd_be, "1\n00:00:01,000\n");

    // 3. Unpaired high surrogate (0xD83C) and unpaired low surrogate (0xDFAC) -> U+FFFD replacement
    let mut unpaired_be = vec![0xFE, 0xFF];
    for unit in [b'A' as u16, 0xD83C, b'B' as u16, 0xDFAC, b'C' as u16] {
        unpaired_be.extend_from_slice(&unit.to_be_bytes());
    }
    let (decoded_unpaired, kind_unpaired) = detect_and_decode_bytes(&unpaired_be, None);
    assert_eq!(kind_unpaired, DetectedCharset::Utf16Be);
    assert_eq!(decoded_unpaired, "A\u{FFFD}B\u{FFFD}C");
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
