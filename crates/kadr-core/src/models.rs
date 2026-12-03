use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaType {
    #[serde(alias = "Movie", alias = "MOVIE")]
    Movie,
    #[serde(alias = "Show", alias = "SHOW")]
    Show,
    #[serde(alias = "Season", alias = "SEASON")]
    Season,
    #[serde(alias = "Episode", alias = "EPISODE")]
    Episode,
    #[serde(alias = "Anime", alias = "ANIME")]
    Anime,
    #[serde(alias = "Music", alias = "MUSIC")]
    Music,
    #[serde(alias = "HomeVideos", alias = "home_videos", alias = "HOME_VIDEOS")]
    HomeVideos,
    #[serde(alias = "Audiobook", alias = "AUDIOBOOK")]
    Audiobook,
    #[serde(alias = "LiveChannel", alias = "LIVE_CHANNEL")]
    LiveChannel,
    #[default]
    #[serde(alias = "Unknown", alias = "UNKNOWN")]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    pub media_type: MediaType,
    #[serde(default)]
    pub is_private: bool,
    #[serde(default, skip_serializing)]
    pub pin_hash: Option<String>,
    pub created_at: i64,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            path: PathBuf::new(),
            paths: Vec::new(),
            media_type: MediaType::Unknown,
            is_private: false,
            pin_hash: None,
            created_at: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    pub audio_index: u32,
    pub stream_index: u32,
    pub codec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u8>,
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_commentary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechnicalInfo {
    pub duration_seconds: i64,
    pub resolution: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<u8>,
    pub container: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_tracks: Vec<AudioStreamInfo>,
}

impl TechnicalInfo {
    pub fn height(&self) -> Option<u32> {
        let res = self.resolution.as_deref()?.to_lowercase();
        if let Some((_, h)) = res.split_once('x') {
            if let Ok(val) = h.trim_end_matches('p').parse::<u32>() {
                return Some(val);
            }
        }
        if res.contains("4k") || res.contains("2160") {
            return Some(2160);
        }
        if res.contains("1080") {
            return Some(1080);
        }
        if res.contains("720") {
            return Some(720);
        }
        if res.contains("480") {
            return Some(480);
        }
        if let Some(val) = res.strip_suffix('p') {
            if let Ok(val) = val.parse::<u32>() {
                return Some(val);
            }
        }
        res.parse::<u32>().ok()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaMetadata {
    pub director: Option<String>,
    pub writers: Vec<String>,
    pub actors: Vec<String>,
    pub overview: Option<String>,
    pub country: Option<String>,
    pub language: Option<String>,
    pub tags: Vec<String>,
    pub studio: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub release_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_title: Option<String>,
    #[serde(
        default,
        alias = "season_number",
        skip_serializing_if = "Option::is_none"
    )]
    pub season: Option<u32>,
    #[serde(
        default,
        alias = "episode_number",
        skip_serializing_if = "Option::is_none"
    )]
    pub episode: Option<u32>,
    #[serde(flatten, default)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MediaItem {
    pub id: Option<i64>,
    pub library_id: String,
    pub item_type: MediaType,
    pub title: String,
    pub original_title: Option<String>,
    pub release_year: Option<i32>,
    pub added_at: i64,
    pub file_path: PathBuf,
    pub file_name: String,
    pub file_size: u64,
    pub technical: TechnicalInfo,
    pub metadata: MediaMetadata,
    #[serde(default)]
    pub locked_fields: Vec<String>,
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Partial update payload for persisted inline metadata & artwork overrides.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MetadataUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub original_title: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub release_year: Option<Option<i32>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub overview: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub director: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actors: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub studio: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub country: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub language: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub rating: Option<Option<f32>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub poster_path: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub backdrop_path: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub series_title: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub season: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub episode: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub tmdb_id: Option<Option<i64>>,
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub tmdb_media_type: Option<Option<String>>,
    #[serde(default)]
    pub reset_locks: bool,
}

/// Non-locking metadata patch applied by automatic background/lazy enrichment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AutoEnrichmentPatch {
    pub overview: Option<String>,
    pub poster_path: Option<String>,
    pub poster_rev: Option<i64>,
    pub release_year: Option<i32>,
    pub director: Option<String>,
    pub actors: Vec<String>,
    pub genres: Vec<String>,
    pub studio: Option<String>,
    pub rating: Option<f32>,
    pub imdb_id: Option<String>,
    pub tvmaze_id: Option<i64>,
    pub attempted_at: i64,
    pub matched: bool,
}

pub fn is_thumbnail_poster_path(path: &str) -> bool {
    let norm = path.trim().replace('\\', "/");
    norm.contains("/thumbnails/")
        || norm.starts_with("thumbnails/")
        || norm.starts_with("./thumbnails/")
}

pub fn is_placeholder_poster_metadata(meta: &MediaMetadata) -> bool {
    let Some(path) = meta
        .poster_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if meta.extra.get("poster_source").and_then(|v| v.as_str()) == Some("thumbnail") {
        return true;
    }
    is_thumbnail_poster_path(path)
}

pub fn is_placeholder_poster(item: &MediaItem) -> bool {
    is_placeholder_poster_metadata(&item.metadata)
}

pub fn has_real_poster_metadata(meta: &MediaMetadata) -> bool {
    let has_path = meta
        .poster_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    has_path && !is_placeholder_poster_metadata(meta)
}

pub fn has_real_poster(item: &MediaItem) -> bool {
    has_real_poster_metadata(&item.metadata)
}

pub fn poster_rev_value(meta: &MediaMetadata) -> Option<String> {
    match meta.extra.get("poster_rev") {
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    #[serde(alias = "Admin", alias = "ADMIN")]
    Admin,
    #[serde(alias = "Standard", alias = "STANDARD")]
    Standard,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAccessMode {
    #[default]
    #[serde(alias = "All", alias = "ALL")]
    All,
    #[serde(alias = "Selected", alias = "SELECTED")]
    Selected,
}

impl LibraryAccessMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Selected => "selected",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "selected" => Self::Selected,
            _ => Self::All,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryAccessEnvelope {
    pub unlocked_private_ids: Vec<String>,
    /// `None` = unrestricted (`Admin` or `Standard` with `All`);
    /// `Some(ids)` = strict allowlist (`Some([])` denies all libraries).
    pub allowed_library_ids: Option<Vec<String>>,
}

impl LibraryAccessEnvelope {
    pub fn unrestricted(unlocked_private_ids: Vec<String>) -> Self {
        Self {
            unlocked_private_ids,
            allowed_library_ids: None,
        }
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        match &self.allowed_library_ids {
            None => true,
            Some(allowed) => allowed.iter().any(|id| id == library_id),
        }
    }

    pub fn is_library_visible(&self, library_id: &str, is_private: bool) -> bool {
        self.can_access_library(library_id)
            && (!is_private || self.unlocked_private_ids.iter().any(|id| id == library_id))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub pin_hash: String,
    pub role: UserRole,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    #[serde(default)]
    pub token_version: u32,
    #[serde(default)]
    pub library_access_mode: LibraryAccessMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_library_ids: Vec<String>,
}

impl User {
    pub fn has_pin(&self) -> bool {
        !self.pin_hash.is_empty()
    }

    pub fn has_unrestricted_library_access(&self) -> bool {
        self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        self.has_unrestricted_library_access()
            || self.allowed_library_ids.iter().any(|id| id == library_id)
    }
}

pub fn validate_avatar_color(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return Err("Avatar color must be a 6-digit hex code like #E50914".to_string());
    }
    Ok(trimmed.to_ascii_uppercase())
}

pub fn validate_username(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Username cannot be empty or whitespace only".to_string());
    }
    if trimmed.chars().count() > 64 {
        return Err("Username cannot exceed 64 characters".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Username cannot contain control characters".to_string());
    }
    Ok(trimmed.to_string())
}

pub const SERVER_NAME_SETTING_KEY: &str = "server.name";

pub fn validate_server_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Server name cannot be empty or whitespace only".to_string());
    }
    if trimmed.chars().count() > 80 {
        return Err("Server name cannot exceed 80 characters".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Server name cannot contain control characters".to_string());
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchState {
    Unwatched,
    InProgress,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackState {
    pub user_id: String,
    pub media_item_id: i64,
    pub playback_position_seconds: i64,
    pub watch_state: WatchState,
    pub last_watched_at: i64,
    pub play_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSession {
    pub session_id: String,
    pub user_id: String,
    pub media_item_id: i64,
    pub duration_seconds: i64,
    pub current_position_seconds: i64,
    pub started_at: i64,
    pub last_heartbeat_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthClaims {
    pub sub: String,
    pub username: String,
    pub role: UserRole,
    pub exp: usize,
    pub iat: usize,
    #[serde(default)]
    pub token_version: u32,
}

#[cfg(test)]
mod poster_helper_tests {
    use super::*;

    #[test]
    fn distinguishes_ffmpeg_thumbnail_from_real_poster() {
        let mut item = MediaItem::default();
        assert!(!has_real_poster(&item));
        assert!(!is_placeholder_poster(&item));

        item.metadata.poster_path = Some("/var/lib/kadr/data/thumbnails/abc123.jpg".to_string());
        assert!(is_placeholder_poster(&item));
        assert!(!has_real_poster(&item));

        item.metadata.poster_path =
            Some("/var/lib/kadr/data/artwork/item_7_poster.jpg".to_string());
        item.metadata
            .extra
            .insert("poster_source".to_string(), serde_json::json!("downloaded"));
        assert!(!is_placeholder_poster(&item));
        assert!(has_real_poster(&item));
    }

    #[test]
    fn handles_poster_source_override_path_variants_and_poster_rev() {
        assert!(is_thumbnail_poster_path("thumbnails/frame.jpg"));
        assert!(is_thumbnail_poster_path("./thumbnails/frame.jpg"));
        assert!(is_thumbnail_poster_path("C:\\kadr\\thumbnails\\frame.jpg"));
        assert!(!is_thumbnail_poster_path(
            "/var/lib/kadr/artwork/poster.jpg"
        ));

        let mut meta = MediaMetadata {
            poster_path: Some("   ".to_string()),
            ..Default::default()
        };
        assert!(!is_placeholder_poster_metadata(&meta));
        assert!(!has_real_poster_metadata(&meta));
        assert_eq!(poster_rev_value(&meta), None);

        meta.poster_path = Some("/custom/cache/frame_01.jpg".to_string());
        meta.extra
            .insert("poster_source".to_string(), serde_json::json!("thumbnail"));
        assert!(is_placeholder_poster_metadata(&meta));
        assert!(!has_real_poster_metadata(&meta));

        meta.extra
            .insert("poster_rev".to_string(), serde_json::json!(1764058800_i64));
        assert_eq!(poster_rev_value(&meta).as_deref(), Some("1764058800"));

        meta.extra
            .insert("poster_rev".to_string(), serde_json::json!("  v2  "));
        assert_eq!(poster_rev_value(&meta).as_deref(), Some("v2"));

        meta.extra
            .insert("poster_rev".to_string(), serde_json::json!("   "));
        assert_eq!(poster_rev_value(&meta), None);

        let patch = AutoEnrichmentPatch {
            overview: Some("Summary".to_string()),
            matched: true,
            attempted_at: 1764058800,
            ..Default::default()
        };
        let encoded = serde_json::to_string(&patch).unwrap();
        let decoded: AutoEnrichmentPatch = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, patch);
    }
}
