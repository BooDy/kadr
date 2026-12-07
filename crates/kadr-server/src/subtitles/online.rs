use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use kadr_core::models::{MediaItem, MediaType};
use kadr_core::subtitles::{OnlineSubtitleMatch, SubtitleFormat, SubtitleProvider};
use kadr_storage::repos::{MediaItemRepository, SettingsRepository};

use crate::subtitles::opensubtitles::{OpenSubtitlesClient, OpenSubtitlesError};
use crate::subtitles::settings::{
    load_subtitle_settings, normalize_language_code, parse_language_list, update_subtitle_settings,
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
                    other => OnlineSubtitleError::Upstream(format!(
                        "Failed to download subtitle: {other}"
                    )),
                })?;
            (SubtitleProvider::Subdl, bytes, fname)
        } else if let Some(os_id) = trimmed_id.strip_prefix("os:") {
            if os_id.is_empty() || !os_id.chars().all(|c| c.is_ascii_digit()) {
                return Err(OnlineSubtitleError::BadRequest(format!(
                    "Invalid OpenSubtitles file_id '{trimmed_id}'"
                )));
            }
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
                    other => OnlineSubtitleError::Upstream(format!(
                        "Failed to download subtitle: {other}"
                    )),
                })?;
            (SubtitleProvider::Opensubtitles, bytes, fname)
        } else if trimmed_id.chars().all(|c| c.is_ascii_digit()) {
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
                    other => OnlineSubtitleError::Upstream(format!(
                        "Failed to download subtitle: {other}"
                    )),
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

const KNOWN_STRIP_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "webm", "m4v", "ts", "m2ts", "wmv", "flv", "srt", "ass", "ssa",
    "vtt", "sub", "zip",
];

fn strip_known_extension(name: &str) -> &str {
    let trimmed = name.trim();
    if let Some(ext) = Path::new(trimmed).extension().and_then(|e| e.to_str()) {
        if KNOWN_STRIP_EXTENSIONS
            .iter()
            .any(|k| ext.eq_ignore_ascii_case(k))
        {
            let without_dot_len = trimmed.len().saturating_sub(ext.len() + 1);
            return &trimmed[..without_dot_len];
        }
    }
    trimmed
}

fn normalize_stem_key(name: &str) -> String {
    let stem = strip_known_extension(name);
    stem.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn tokenize_release_name(name: &str) -> Vec<String> {
    let stem = strip_known_extension(name);
    let mut out = Vec::new();
    for tok in stem.split(|c: char| !c.is_ascii_alphanumeric()) {
        let lower = tok.to_ascii_lowercase();
        if lower.len() >= 2
            && !KNOWN_STRIP_EXTENSIONS.contains(&lower.as_str())
            && !out.contains(&lower)
        {
            out.push(lower);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolutionTier {
    P2160,
    P1080,
    P720,
    P480,
}

fn resolution_from_height(height: u32) -> Option<ResolutionTier> {
    if height >= 1800 {
        Some(ResolutionTier::P2160)
    } else if height >= 900 {
        Some(ResolutionTier::P1080)
    } else if height >= 600 {
        Some(ResolutionTier::P720)
    } else if height >= 360 {
        Some(ResolutionTier::P480)
    } else {
        None
    }
}

fn detect_resolution_in_tokens(tokens: &[String]) -> Option<ResolutionTier> {
    for t in tokens {
        match t.as_str() {
            "2160p" | "4k" | "uhd" => return Some(ResolutionTier::P2160),
            "1080p" | "1080i" | "fhd" => return Some(ResolutionTier::P1080),
            "720p" | "hd" => return Some(ResolutionTier::P720),
            "480p" | "576p" | "sd" => return Some(ResolutionTier::P480),
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceTier {
    BluRay,
    WebDl,
    WebRip,
    Hdtv,
}

fn detect_source(raw: &str, tokens: &[String]) -> Option<SourceTier> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("web-dl") || lower.contains("web.dl") || lower.contains("webdl") {
        return Some(SourceTier::WebDl);
    }
    for t in tokens {
        match t.as_str() {
            "bluray" | "bdrip" | "brrip" | "remux" | "bdremux" => return Some(SourceTier::BluRay),
            "webdl" => return Some(SourceTier::WebDl),
            "webrip" | "web" => return Some(SourceTier::WebRip),
            "hdtv" | "pdtv" | "dsr" => return Some(SourceTier::Hdtv),
            _ => {}
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodecTier {
    Hevc,
    Avc,
    Av1,
}

fn detect_codec_from_str(raw: &str) -> Option<CodecTier> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("hevc")
        || lower.contains("x265")
        || lower.contains("h265")
        || lower.contains("h.265")
    {
        Some(CodecTier::Hevc)
    } else if lower.contains("avc")
        || lower.contains("x264")
        || lower.contains("h264")
        || lower.contains("h.264")
    {
        Some(CodecTier::Avc)
    } else if lower.contains("av1") {
        Some(CodecTier::Av1)
    } else {
        None
    }
}

fn extract_episode_marker(lower_name: &str) -> Option<(u32, u32)> {
    let bytes = lower_name.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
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

fn extract_trailing_release_group(file_name: &str) -> Option<String> {
    let stem = strip_known_extension(file_name);
    let (_, group) = stem.rsplit_once('-')?;
    let clean = group
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if clean.len() >= 2
        && detect_resolution_in_tokens(std::slice::from_ref(&clean)).is_none()
        && detect_codec_from_str(&clean).is_none()
    {
        Some(clean)
    } else {
        None
    }
}

pub fn rank_subtitle_matches(
    matches: Vec<OnlineSubtitleMatch>,
    ctx: &SubtitleSearchContext,
    hi_pref: HearingImpairedPreference,
    preferred_languages: &[String],
) -> Vec<OnlineSubtitleMatch> {
    let media_stem_key = normalize_stem_key(&ctx.file_name);
    let media_tokens = tokenize_release_name(&ctx.file_name);
    let media_token_set: HashSet<&str> = media_tokens.iter().map(String::as_str).collect();

    let target_release_group = ctx
        .release_group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .or_else(|| extract_trailing_release_group(&ctx.file_name));

    let target_resolution = ctx
        .resolution_height
        .and_then(resolution_from_height)
        .or_else(|| detect_resolution_in_tokens(&media_tokens));

    let target_source = detect_source(&ctx.file_name, &media_tokens);

    let target_codec = ctx
        .video_codec
        .as_deref()
        .and_then(detect_codec_from_str)
        .or_else(|| detect_codec_from_str(&ctx.file_name));

    let norm_pref_langs: Vec<String> = preferred_languages
        .iter()
        .map(|l| {
            normalize_language_code(l)
                .ok()
                .flatten()
                .unwrap_or_else(|| l.trim().to_ascii_lowercase())
        })
        .collect();

    let mut scored: Vec<(f64, OnlineSubtitleMatch)> = matches
        .into_iter()
        .filter(|m| !(hi_pref == HearingImpairedPreference::Exclude && m.hearing_impaired))
        .map(|m| {
            let mut score = 0.0_f64;

            if let Some(ref rel) = m.release_name {
                let rel_trimmed = rel.trim();
                if !rel_trimmed.is_empty() {
                    let rel_stem_key = normalize_stem_key(rel_trimmed);
                    if !media_stem_key.is_empty() && rel_stem_key == media_stem_key {
                        score += 100.0;
                    }

                    let rel_tokens = tokenize_release_name(rel_trimmed);

                    if let Some(ref rg) = target_release_group {
                        if rel_tokens.iter().any(|t| t == rg) {
                            score += 45.0;
                        }
                    }

                    if let (Some(tr), Some(mr)) =
                        (target_resolution, detect_resolution_in_tokens(&rel_tokens))
                    {
                        if tr == mr {
                            score += 20.0;
                        }
                    }

                    if let (Some(ts), Some(ms)) =
                        (target_source, detect_source(rel_trimmed, &rel_tokens))
                    {
                        if ts == ms {
                            score += 15.0;
                        }
                    }

                    if let (Some(tc), Some(mc)) = (target_codec, detect_codec_from_str(rel_trimmed))
                    {
                        if tc == mc {
                            score += 12.0;
                        }
                    }

                    let shared_count = rel_tokens
                        .iter()
                        .filter(|t| media_token_set.contains(t.as_str()))
                        .count();
                    let shared_bonus = ((shared_count as i32) * 4).min(28) as f64;
                    score += shared_bonus;

                    if ctx.is_episode {
                        let lower_rel = rel_trimmed.to_ascii_lowercase();
                        if let Some((ms, me)) = extract_episode_marker(&lower_rel) {
                            match (ctx.season, ctx.episode) {
                                (Some(ts), Some(te)) if ms == ts && me == te => {
                                    score += 30.0;
                                }
                                (None, Some(te)) if me == te => {
                                    score += 30.0;
                                }
                                (None, None) => {
                                    score += 30.0;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }

            if hi_pref == HearingImpairedPreference::Prefer && m.hearing_impaired {
                score += 15.0;
            }

            let match_lang = normalize_language_code(&m.language)
                .ok()
                .flatten()
                .unwrap_or_else(|| m.language.trim().to_ascii_lowercase());
            if let Some(idx) = norm_pref_langs.iter().position(|p| p == &match_lang) {
                let lang_bonus = (12_i32 - (idx as i32) * 2).max(0) as f64;
                score += lang_bonus;
            }

            let pop_downloads = ((m.download_count as f64) + 1.0).log10() * 3.0;
            let rating_val = m
                .rating
                .filter(|r| r.is_finite() && *r > 0.0)
                .map(|r| {
                    // OpenSubtitles ratings are 0..10 while some providers use 0..5; clamp contribution to 0..5
                    if r > 5.0 {
                        ((r as f64) / 2.0).clamp(0.0, 5.0)
                    } else {
                        (r as f64).clamp(0.0, 5.0)
                    }
                })
                .unwrap_or(0.0);
            score += pop_downloads + rating_val;

            (score, m)
        })
        .collect();

    scored.sort_by(|(sa, ma), (sb, mb)| {
        sb.total_cmp(sa)
            .then_with(|| mb.download_count.cmp(&ma.download_count))
            .then_with(|| ma.id.cmp(&mb.id))
    });

    scored.truncate(MAX_RANKED_RESULTS);
    scored.into_iter().map(|(_, m)| m).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::{Json, Router};
    use kadr_core::models::{MediaMetadata, TechnicalInfo};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use std::path::PathBuf;

    fn make_match(
        id: &str,
        provider: SubtitleProvider,
        lang: &str,
        release_name: Option<&str>,
        hi: bool,
        downloads: u32,
        rating: Option<f32>,
    ) -> OnlineSubtitleMatch {
        OnlineSubtitleMatch {
            id: id.to_string(),
            provider,
            language: lang.to_string(),
            release_name: release_name.map(ToOwned::to_owned),
            hearing_impaired: hi,
            format: "srt".to_string(),
            download_count: downloads,
            rating,
        }
    }

    #[test]
    fn test_rank_subtitle_matches_release_similarity_and_language_priority() {
        let ctx = SubtitleSearchContext {
            query_title: "Breaking Bad".to_string(),
            is_episode: true,
            season: Some(1),
            episode: Some(2),
            file_name: "Breaking.Bad.S01E02.1080p.BluRay.x265-RARBG.mkv".to_string(),
            release_group: Some("RARBG".to_string()),
            resolution_height: Some(1080),
            video_codec: Some("hevc".to_string()),
            ..Default::default()
        };

        let candidates = vec![
            // High download count, but mismatched 720p HDTV x264 release
            make_match(
                "os:100",
                SubtitleProvider::Opensubtitles,
                "en",
                Some("Breaking.Bad.S01E02.720p.HDTV.x264-LOL"),
                false,
                50_000,
                Some(9.0),
            ),
            // Exact stem match (should rank #1)
            make_match(
                "sd:/subtitle/exact.zip",
                SubtitleProvider::Subdl,
                "en",
                Some("Breaking.Bad.S01E02.1080p.BluRay.x265-RARBG"),
                false,
                40,
                None,
            ),
            // Same release group + resolution + codec + episode marker (should rank #2)
            make_match(
                "os:200",
                SubtitleProvider::Opensubtitles,
                "en",
                Some("Breaking.Bad.S01E02.1080p.BluRay.HEVC-RARBG.Extended"),
                false,
                120,
                Some(8.0),
            ),
        ];

        let ranked = rank_subtitle_matches(
            candidates,
            &ctx,
            HearingImpairedPreference::Include,
            &["en".to_string(), "ar".to_string()],
        );
        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].id, "sd:/subtitle/exact.zip");
        assert_eq!(ranked[1].id, "os:200");
        assert_eq!(ranked[2].id, "os:100");
    }

    #[test]
    fn test_rank_subtitle_matches_sdh_exclude_and_prefer_and_cap() {
        let ctx = SubtitleSearchContext {
            query_title: "Dune".to_string(),
            file_name: "Dune.2021.1080p.WEB-DL.x264.mkv".to_string(),
            ..Default::default()
        };

        let normal = make_match(
            "os:1",
            SubtitleProvider::Opensubtitles,
            "en",
            Some("Dune.2021.1080p.WEB-DL.x264"),
            false,
            500,
            Some(8.0),
        );
        let sdh = make_match(
            "os:2",
            SubtitleProvider::Opensubtitles,
            "en",
            Some("Dune.2021.1080p.WEB-DL.x264"),
            true,
            500,
            Some(8.0),
        );

        // Exclude filters out hearing_impaired == true
        let excluded = rank_subtitle_matches(
            vec![normal.clone(), sdh.clone()],
            &ctx,
            HearingImpairedPreference::Exclude,
            &["en".to_string()],
        );
        assert_eq!(excluded.len(), 1);
        assert_eq!(excluded[0].id, "os:1");

        // Prefer boosts hearing_impaired == true above identical non-SDH match
        let preferred = rank_subtitle_matches(
            vec![normal, sdh],
            &ctx,
            HearingImpairedPreference::Prefer,
            &["en".to_string()],
        );
        assert_eq!(preferred.len(), 2);
        assert_eq!(preferred[0].id, "os:2");
        assert_eq!(preferred[1].id, "os:1");

        // Truncates at MAX_RANKED_RESULTS (60)
        let many: Vec<OnlineSubtitleMatch> = (0..85)
            .map(|i| {
                make_match(
                    &format!("os:{i}"),
                    SubtitleProvider::Opensubtitles,
                    "en",
                    Some("Dune.2021"),
                    false,
                    i,
                    None,
                )
            })
            .collect();
        let capped = rank_subtitle_matches(
            many,
            &ctx,
            HearingImpairedPreference::Include,
            &["en".to_string()],
        );
        assert_eq!(capped.len(), 60);
    }

    #[test]
    fn test_sanitize_download_stem() {
        assert_eq!(sanitize_download_stem("98765"), "98765");
        assert_eq!(sanitize_download_stem("os:98765"), "os_98765");
        assert_eq!(
            sanitize_download_stem("sd:/subtitle/3197651-3213944.zip"),
            "sd_3197651-3213944"
        );
        assert_eq!(
            sanitize_download_stem("sd:/subtitle/3197651/410101"),
            "sd_3197651_410101"
        );
    }

    #[tokio::test]
    async fn test_online_service_partial_failure_resilience_when_opensubtitles_returns_429() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let settings_repo = SettingsRepository::new(pool.clone());
        let media_repo = MediaItemRepository::new(pool);

        // Mock OpenSubtitles returning 429 Too Many Requests
        let os_app = Router::new().route(
            "/subtitles",
            get(|| async { (StatusCode::TOO_MANY_REQUESTS, "Daily quota exceeded") }),
        );
        let os_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let os_addr = os_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(os_listener, os_app).await.unwrap();
        });

        // Mock SubDL returning valid match
        let sd_app = Router::new().route(
            "/api/v1/subtitles",
            get(|| async {
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "status": true,
                        "subtitles": [{
                            "release_name": "Cairo.Station.1958.1080p.BluRay.x264",
                            "lang": "AR",
                            "url": "/subtitle/3197651-3213944.zip",
                            "hi": 0,
                            "download_count": 88
                        }]
                    })),
                )
            }),
        );
        let sd_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sd_addr = sd_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(sd_listener, sd_app).await.unwrap();
        });

        let os_client = Arc::new(OpenSubtitlesClient::new(
            None,
            Some(format!("http://{os_addr}")),
        ));
        let sd_client = Arc::new(SubDLClient::new(
            None,
            Some(format!("http://{sd_addr}/api/v1")),
            Some(format!("http://{sd_addr}")),
        ));

        let service = OnlineSubtitleService::new(settings_repo, os_client, sd_client);
        service
            .update_settings(SubtitleSettingsUpdate {
                preferred_languages: Some(vec!["ar".into(), "en".into()]),
                opensubtitles_enabled: Some(true),
                opensubtitles_api_key: Some("os-live-key-1234".into()),
                subdl_enabled: Some(true),
                subdl_api_key: Some("sd-live-key-5678".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let item = MediaItem {
            id: Some(1),
            library_id: "lib1".to_string(),
            item_type: MediaType::Movie,
            title: "Cairo Station".to_string(),
            release_year: Some(1958),
            file_path: PathBuf::from("/movies/Cairo.Station.1958.1080p.BluRay.x264.mkv"),
            file_name: "Cairo.Station.1958.1080p.BluRay.x264.mkv".to_string(),
            technical: TechnicalInfo {
                resolution: Some("1920x1080".to_string()),
                video_codec: Some("h264".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            ..Default::default()
        };

        let outcome = service
            .search_for_item(&item, &media_repo, None)
            .await
            .unwrap();
        assert!(outcome.configured);
        assert_eq!(outcome.preferred_languages, vec!["ar", "en"]);
        assert_eq!(
            outcome.providers,
            vec![SubtitleProvider::Opensubtitles, SubtitleProvider::Subdl]
        );
        assert_eq!(outcome.matches.len(), 1);
        assert_eq!(outcome.matches[0].id, "sd:/subtitle/3197651-3213944.zip");
        assert_eq!(outcome.matches[0].provider, SubtitleProvider::Subdl);
        assert_eq!(outcome.warnings.len(), 1);
        assert!(outcome.warnings[0].contains("OpenSubtitles search failed"));
        assert!(outcome.warnings[0].contains("429"));
        assert!(!outcome.warnings[0].contains("os-live-key-1234"));
        assert!(!outcome.warnings[0].contains("sd-live-key-5678"));
    }
}
