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

pub(crate) fn extract_episode_marker(lower_name: &str) -> Option<(u32, u32)> {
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
