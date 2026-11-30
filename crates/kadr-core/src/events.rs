use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub active_sessions_count: usize,
    pub rss_memory_bytes: u64,
    pub db_size_bytes: u64,
    pub wal_size_bytes: u64,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackErrorSeverity {
    Error,
    Warning,
}

impl PlaybackErrorSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warning" => Some(Self::Warning),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackErrorSource {
    Client,
    Server,
}

impl PlaybackErrorSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::Server => "server",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "client" => Some(Self::Client),
            "server" => Some(Self::Server),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackErrorStage {
    Start,
    Seek,
    Midstream,
}

impl PlaybackErrorStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Seek => "seek",
            Self::Midstream => "midstream",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" => Some(Self::Start),
            "seek" => Some(Self::Seek),
            "midstream" => Some(Self::Midstream),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackDeliveryMode {
    Direct,
    Hls,
}

impl PlaybackDeliveryMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Hls => "hls",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "direct" => Some(Self::Direct),
            "hls" => Some(Self::Hls),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackErrorRecord {
    pub id: i64,
    pub created_at: i64,
    pub severity: PlaybackErrorSeverity,
    pub source: PlaybackErrorSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_item_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hls_session_id: Option<String>,
    pub stage: PlaybackErrorStage,
    pub delivery_mode: PlaybackDeliveryMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_seconds: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_seconds: Option<i64>,
    pub error_code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPlaybackError {
    pub created_at: i64,
    pub severity: PlaybackErrorSeverity,
    pub source: PlaybackErrorSource,
    pub client_name: Option<String>,
    pub driver: Option<String>,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub media_item_id: Option<i64>,
    pub media_title: Option<String>,
    pub session_id: Option<String>,
    pub hls_session_id: Option<String>,
    pub stage: PlaybackErrorStage,
    pub delivery_mode: PlaybackDeliveryMode,
    pub position_seconds: Option<i64>,
    pub target_seconds: Option<i64>,
    pub error_code: String,
    pub message: String,
    pub details: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum SystemEvent {
    #[serde(rename = "library:updated")]
    LibraryUpdated {
        library_id: String,
        item_count: usize,
        timestamp: i64,
    },
    #[serde(rename = "layout:changed")]
    LayoutChanged {
        screen_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_device: Option<crate::ast::TargetDevice>,
        timestamp: i64,
    },
    #[serde(rename = "subtitle:downloaded")]
    SubtitleDownloaded {
        item_id: i64,
        subtitle_id: i64,
        language: String,
        timestamp: i64,
    },
    #[serde(rename = "session:synced")]
    SessionSynced {
        session_id: String,
        item_id: i64,
        user_id: String,
        position_seconds: i64,
        timestamp: i64,
    },
    #[serde(rename = "system:telemetry")]
    SystemTelemetry(TelemetrySnapshot),
    #[serde(rename = "plugin:error")]
    PluginError {
        plugin_id: String,
        message: String,
        timestamp: i64,
    },
    #[serde(rename = "playlist:updated")]
    PlaylistUpdated {
        playlist_id: String,
        user_id: String,
        action: String,
        timestamp: i64,
    },
    #[serde(rename = "favorite:updated")]
    FavoriteUpdated {
        user_id: String,
        item_id: i64,
        is_favorite: bool,
        timestamp: i64,
    },
    #[serde(rename = "playback:error")]
    PlaybackError(Box<PlaybackErrorRecord>),
}

impl SystemEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::LibraryUpdated { .. } => "library:updated",
            Self::LayoutChanged { .. } => "layout:changed",
            Self::SubtitleDownloaded { .. } => "subtitle:downloaded",
            Self::SessionSynced { .. } => "session:synced",
            Self::SystemTelemetry(_) => "system:telemetry",
            Self::PluginError { .. } => "plugin:error",
            Self::PlaylistUpdated { .. } => "playlist:updated",
            Self::FavoriteUpdated { .. } => "favorite:updated",
            Self::PlaybackError(_) => "playback:error",
        }
    }
}

#[cfg(test)]
mod playback_error_event_tests {
    use super::*;

    #[test]
    fn serializes_playback_error_system_event() {
        let rec = PlaybackErrorRecord {
            id: 7,
            created_at: 1_700_000_123,
            severity: PlaybackErrorSeverity::Warning,
            source: PlaybackErrorSource::Client,
            client_name: Some("Tizen TV".to_string()),
            driver: Some("Tizen AVPlay".to_string()),
            user_id: Some("u1".to_string()),
            username: Some("boody".to_string()),
            media_item_id: Some(42),
            media_title: Some("Inception".to_string()),
            session_id: Some("sess-1".to_string()),
            hls_session_id: None,
            stage: PlaybackErrorStage::Seek,
            delivery_mode: PlaybackDeliveryMode::Direct,
            position_seconds: Some(120),
            target_seconds: Some(1800),
            error_code: "DIRECT_SEEK_HLS_FALLBACK".to_string(),
            message: "Direct Play seek failed; switching to HLS".to_string(),
            details: Some("video=hevc".to_string()),
        };

        let event = SystemEvent::PlaybackError(Box::new(rec.clone()));
        assert_eq!(event.event_type(), "playback:error");

        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"type\":\"playback:error\""));
        assert!(!json.contains("hls_session_id"));
        let roundtrip: SystemEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, SystemEvent::PlaybackError(Box::new(rec)));
    }

    #[test]
    fn enum_str_helpers_roundtrip_and_reject_unknown() {
        assert_eq!(PlaybackErrorSeverity::Error.as_str(), "error");
        assert_eq!(PlaybackErrorSeverity::Warning.as_str(), "warning");
        assert_eq!(
            PlaybackErrorSeverity::from_str_opt(" WARNING "),
            Some(PlaybackErrorSeverity::Warning)
        );
        assert_eq!(PlaybackErrorSeverity::from_str_opt("info"), None);

        assert_eq!(PlaybackErrorSource::Client.as_str(), "client");
        assert_eq!(PlaybackErrorSource::Server.as_str(), "server");
        assert_eq!(
            PlaybackErrorSource::from_str_opt("Server"),
            Some(PlaybackErrorSource::Server)
        );
        assert_eq!(PlaybackErrorSource::from_str_opt("proxy"), None);

        assert_eq!(PlaybackErrorStage::Start.as_str(), "start");
        assert_eq!(PlaybackErrorStage::Seek.as_str(), "seek");
        assert_eq!(PlaybackErrorStage::Midstream.as_str(), "midstream");
        assert_eq!(
            PlaybackErrorStage::from_str_opt("MIDSTREAM"),
            Some(PlaybackErrorStage::Midstream)
        );
        assert_eq!(PlaybackErrorStage::from_str_opt("stop"), None);

        assert_eq!(PlaybackDeliveryMode::Direct.as_str(), "direct");
        assert_eq!(PlaybackDeliveryMode::Hls.as_str(), "hls");
        assert_eq!(
            PlaybackDeliveryMode::from_str_opt("HLS"),
            Some(PlaybackDeliveryMode::Hls)
        );
        assert_eq!(PlaybackDeliveryMode::from_str_opt("dash"), None);
    }
}
