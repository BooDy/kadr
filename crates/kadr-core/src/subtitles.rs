// crates/kadr-core/src/subtitles.rs
use serde::{Deserialize, Serialize};

pub mod charset;
pub mod transcoder;
pub use charset::{decode_subtitle_bytes, detect_and_decode_bytes, DetectedCharset};
pub use transcoder::{srt_to_webvtt, srt_to_webvtt_bytes, srt_to_webvtt_stream};

/// Represents where the subtitle originated from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSource {
    /// Found alongside media on disk (.srt, .vtt, .ass).
    Sidecar,
    /// Found inside media container (MKV/MP4 embedded stream).
    Embedded,
    /// Downloaded from online providers (OpenSubtitles).
    Downloaded,
}

impl SubtitleSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sidecar => "sidecar",
            Self::Embedded => "embedded",
            Self::Downloaded => "downloaded",
        }
    }
}

impl std::fmt::Display for SubtitleSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for SubtitleSource {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "sidecar" => Ok(Self::Sidecar),
            "embedded" => Ok(Self::Embedded),
            "downloaded" => Ok(Self::Downloaded),
            _ => Err(()),
        }
    }
}

/// Supported subtitle formats in Kadr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFormat {
    Srt,
    Vtt,
    Ass,
    Sub,
    Unknown,
}

impl SubtitleFormat {
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().trim_start_matches('.') {
            "srt" => Self::Srt,
            "vtt" => Self::Vtt,
            "ass" | "ssa" => Self::Ass,
            "sub" => Self::Sub,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Ass => "ass",
            Self::Sub => "sub",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for SubtitleFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for SubtitleFormat {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "srt" => Ok(Self::Srt),
            "vtt" => Ok(Self::Vtt),
            "ass" | "ssa" => Ok(Self::Ass),
            "sub" => Ok(Self::Sub),
            "unknown" => Ok(Self::Unknown),
            _ => Ok(Self::Unknown),
        }
    }
}

/// Metadata and location of a cataloged subtitle track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    pub id: i64,
    pub media_item_id: i64,
    pub source: SubtitleSource,
    pub language: String,      // e.g. "eng", "ara", "fre", "und"
    pub title: Option<String>, // e.g. "English [SDH]"
    pub format: SubtitleFormat,
    pub file_path: Option<String>, // Disk path
    pub stream_index: Option<u32>, // Stream index if embedded
    pub is_default: bool,
    pub is_forced: bool,
    pub created_at: i64,
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_format_helpers() {
        assert_eq!(SubtitleFormat::from_extension("srt"), SubtitleFormat::Srt);
        assert_eq!(SubtitleFormat::from_extension(".vtt"), SubtitleFormat::Vtt);
        assert_eq!(SubtitleFormat::from_extension("ASS"), SubtitleFormat::Ass);
        assert_eq!(SubtitleFormat::from_extension("sub"), SubtitleFormat::Sub);
        assert_eq!(
            SubtitleFormat::from_extension("mkv"),
            SubtitleFormat::Unknown
        );

        assert_eq!(SubtitleFormat::Srt.as_str(), "srt");
        assert_eq!(SubtitleFormat::Srt.to_string(), "srt");
        assert_eq!(
            SubtitleFormat::from_str("srt").unwrap(),
            SubtitleFormat::Srt
        );
    }

    #[test]
    fn test_source_helpers() {
        assert_eq!(SubtitleSource::Sidecar.as_str(), "sidecar");
        assert_eq!(SubtitleSource::Embedded.as_str(), "embedded");
        assert_eq!(SubtitleSource::Downloaded.as_str(), "downloaded");
        assert_eq!(SubtitleSource::Sidecar.to_string(), "sidecar");

        assert_eq!(
            SubtitleSource::from_str("sidecar").unwrap(),
            SubtitleSource::Sidecar
        );
        assert_eq!(
            SubtitleSource::from_str("embedded").unwrap(),
            SubtitleSource::Embedded
        );
        assert_eq!(
            SubtitleSource::from_str("downloaded").unwrap(),
            SubtitleSource::Downloaded
        );
        assert!(SubtitleSource::from_str("invalid").is_err());
    }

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
}
