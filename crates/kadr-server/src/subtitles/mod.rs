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
