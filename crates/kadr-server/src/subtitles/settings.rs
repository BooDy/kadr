use kadr_storage::repos::SettingsRepository;
use serde::{Deserialize, Serialize};

pub const KEY_SUBTITLES_PREFERRED_LANGUAGES: &str = "subtitles.preferred_languages";
pub const KEY_SUBTITLES_HEARING_IMPAIRED: &str = "subtitles.hearing_impaired";
pub const KEY_OPENSUBTITLES_ENABLED: &str = "subtitles.opensubtitles.enabled";
pub const KEY_OPENSUBTITLES_API_KEY: &str = "subtitles.opensubtitles.api_key";
pub const KEY_SUBDL_ENABLED: &str = "subtitles.subdl.enabled";
pub const KEY_SUBDL_API_KEY: &str = "subtitles.subdl.api_key";

pub const ENV_OPENSUBTITLES_API_KEY: &str = "KADR_OPENSUBTITLES_API_KEY";
pub const ENV_SUBDL_API_KEY: &str = "KADR_SUBDL_API_KEY";
pub const MAX_PREFERRED_LANGUAGES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HearingImpairedPreference {
    #[default]
    Include,
    Prefer,
    Exclude,
}

impl HearingImpairedPreference {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Prefer => "prefer",
            Self::Exclude => "exclude",
        }
    }

    pub fn parse_stored(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "include" => Some(Self::Include),
            "prefer" => Some(Self::Prefer),
            "exclude" => Some(Self::Exclude),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct StoredProviderSettings {
    pub enabled: bool,
    pub api_key: String,
}

impl std::fmt::Debug for StoredProviderSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let masked_key = if self.api_key.trim().is_empty() {
            ""
        } else {
            "[REDACTED]"
        };
        f.debug_struct("StoredProviderSettings")
            .field("enabled", &self.enabled)
            .field("api_key", &masked_key)
            .finish()
    }
}

impl StoredProviderSettings {
    pub fn is_active(&self) -> bool {
        self.enabled && !self.api_key.trim().is_empty()
    }

    pub fn to_status(&self) -> ProviderSettingsStatus {
        let trimmed = self.api_key.trim();
        let configured = !trimmed.is_empty();
        ProviderSettingsStatus {
            enabled: self.enabled,
            api_key_configured: configured,
            api_key_hint: if configured {
                Some(mask_api_key(trimmed))
            } else {
                None
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSubtitleSettings {
    pub preferred_languages: Vec<String>,
    pub hearing_impaired: HearingImpairedPreference,
    pub opensubtitles: StoredProviderSettings,
    pub subdl: StoredProviderSettings,
}

impl Default for StoredSubtitleSettings {
    fn default() -> Self {
        Self {
            preferred_languages: vec!["en".to_string()],
            hearing_impaired: HearingImpairedPreference::Include,
            opensubtitles: StoredProviderSettings::default(),
            subdl: StoredProviderSettings::default(),
        }
    }
}

impl StoredSubtitleSettings {
    pub fn to_response(&self) -> SubtitleSettingsResponse {
        SubtitleSettingsResponse {
            preferred_languages: self.preferred_languages.clone(),
            hearing_impaired: self.hearing_impaired,
            opensubtitles: self.opensubtitles.to_status(),
            subdl: self.subdl.to_status(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettingsStatus {
    pub enabled: bool,
    pub api_key_configured: bool,
    pub api_key_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleSettingsResponse {
    pub preferred_languages: Vec<String>,
    pub hearing_impaired: HearingImpairedPreference,
    pub opensubtitles: ProviderSettingsStatus,
    pub subdl: ProviderSettingsStatus,
}

#[derive(Clone, Default, Deserialize)]
pub struct SubtitleSettingsUpdate {
    pub preferred_languages: Option<Vec<String>>,
    pub hearing_impaired: Option<HearingImpairedPreference>,
    pub opensubtitles_enabled: Option<bool>,
    pub opensubtitles_api_key: Option<String>,
    pub subdl_enabled: Option<bool>,
    pub subdl_api_key: Option<String>,
}

impl std::fmt::Debug for SubtitleSettingsUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redact_opt = |opt: &Option<String>| -> Option<&'static str> {
            opt.as_deref().map(|s| {
                if s.trim().is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                }
            })
        };
        f.debug_struct("SubtitleSettingsUpdate")
            .field("preferred_languages", &self.preferred_languages)
            .field("hearing_impaired", &self.hearing_impaired)
            .field("opensubtitles_enabled", &self.opensubtitles_enabled)
            .field(
                "opensubtitles_api_key",
                &redact_opt(&self.opensubtitles_api_key),
            )
            .field("subdl_enabled", &self.subdl_enabled)
            .field("subdl_api_key", &redact_opt(&self.subdl_api_key))
            .finish()
    }
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 8 {
        let last4: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{last4}")
    } else {
        "••••".to_string()
    }
}

/// Normalizes a language token (e.g. `"eng"`, `"English"`, `"ar-EG"`, `"pt_BR"`) into a canonical
/// lowercase code (`"en"`, `"ar"`, `"pt-br"`). Returns `Err` on invalid/control characters.
pub fn normalize_language_code(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 24 || trimmed.chars().any(|c| c.is_control()) {
        return Err(format!("Invalid subtitle language code '{trimmed}'"));
    }

    let lower = trimmed.to_ascii_lowercase().replace('_', "-");
    let mapped = match lower.as_str() {
        "en" | "eng" | "english" | "en-us" | "en-gb" => "en".to_string(),
        "ar" | "ara" | "arabic" | "ar-eg" | "ar-sa" => "ar".to_string(),
        "fr" | "fre" | "fra" | "french" | "fr-fr" | "fr-ca" => "fr".to_string(),
        "es" | "spa" | "spanish" | "es-es" | "es-la" | "es-mx" => "es".to_string(),
        "de" | "ger" | "deu" | "german" | "de-de" => "de".to_string(),
        "ja" | "jpn" | "japanese" | "ja-jp" => "ja".to_string(),
        "it" | "ita" | "italian" | "it-it" => "it".to_string(),
        "ru" | "rus" | "russian" | "ru-ru" => "ru".to_string(),
        "tr" | "tur" | "turkish" | "tr-tr" => "tr".to_string(),
        "ko" | "kor" | "korean" | "ko-kr" => "ko".to_string(),
        "hi" | "hin" | "hindi" | "hi-in" => "hi".to_string(),
        "nl" | "dut" | "nld" | "dutch" | "nl-nl" => "nl".to_string(),
        "pl" | "pol" | "polish" | "pl-pl" => "pl".to_string(),
        "sv" | "swe" | "swedish" => "sv".to_string(),
        "da" | "dan" | "danish" => "da".to_string(),
        "no" | "nor" | "norwegian" => "no".to_string(),
        "fi" | "fin" | "finnish" => "fi".to_string(),
        "cs" | "cze" | "ces" | "czech" => "cs".to_string(),
        "el" | "gre" | "ell" | "greek" => "el".to_string(),
        "he" | "heb" | "hebrew" => "he".to_string(),
        "fa" | "per" | "fas" | "persian" | "farsi" => "fa".to_string(),
        "id" | "ind" | "indonesian" => "id".to_string(),
        "vi" | "vie" | "vietnamese" => "vi".to_string(),
        "th" | "tha" | "thai" => "th".to_string(),
        "ro" | "rum" | "ron" | "romanian" => "ro".to_string(),
        "hu" | "hun" | "hungarian" => "hu".to_string(),
        "uk" | "ukr" | "ukrainian" => "uk".to_string(),
        "pt-br" | "pob" | "brazilian" | "br-pt" => "pt-br".to_string(),
        "pt" | "por" | "portuguese" | "pt-pt" => "pt".to_string(),
        "zh-tw" | "zht" | "zh-hant" => "zh-tw".to_string(),
        "zh" | "chi" | "zho" | "chinese" | "zh-cn" | "zhs" | "zh-hans" => "zh".to_string(),
        other => {
            if other.len() < 2
                || other.len() > 16
                || !other
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                || other.starts_with('-')
                || other.ends_with('-')
            {
                return Err(format!("Invalid subtitle language code '{trimmed}'"));
            }
            other.to_string()
        }
    };

    Ok(Some(mapped))
}

/// Parses and deduplicates a slice of raw language strings (supporting comma-separated tokens).
pub fn parse_language_list<S: AsRef<str>>(items: &[S]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for item in items {
        for part in item.as_ref().split(',') {
            if let Some(code) = normalize_language_code(part)? {
                if !out.iter().any(|existing| existing == &code) {
                    out.push(code);
                }
            }
        }
    }
    if out.len() > MAX_PREFERRED_LANGUAGES {
        return Err(format!(
            "Preferred languages cannot exceed {MAX_PREFERRED_LANGUAGES} entries"
        ));
    }
    Ok(out)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn validate_api_key(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() > 512
        || trimmed
            .chars()
            .any(|c| c == '\r' || c == '\n' || c == '\0' || c.is_control())
    {
        return Err(format!("Invalid characters in {label} API key"));
    }
    Ok(trimmed.to_string())
}

pub async fn load_subtitle_settings(
    repo: &SettingsRepository,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> StoredSubtitleSettings {
    let env_os = std::env::var(ENV_OPENSUBTITLES_API_KEY)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_sd = std::env::var(ENV_SUBDL_API_KEY)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    load_subtitle_settings_with_env(
        repo,
        fallback_os_key
            .filter(|k| !k.trim().is_empty())
            .or(env_os.as_deref()),
        fallback_subdl_key
            .filter(|k| !k.trim().is_empty())
            .or(env_sd.as_deref()),
    )
    .await
}

pub async fn load_subtitle_settings_with_env(
    repo: &SettingsRepository,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> StoredSubtitleSettings {
    let mut out = StoredSubtitleSettings::default();
    let stored = match repo.get_all().await {
        Ok(map) => map,
        Err(e) => {
            tracing::warn!("Could not read stored subtitle settings, using defaults: {e}");
            std::collections::HashMap::new()
        }
    };

    if let Some(raw_langs) = stored.get(KEY_SUBTITLES_PREFERRED_LANGUAGES) {
        if let Ok(parsed) = parse_language_list(&[raw_langs.as_str()]) {
            if !parsed.is_empty() {
                out.preferred_languages = parsed;
            }
        }
    }

    if let Some(raw_hi) = stored.get(KEY_SUBTITLES_HEARING_IMPAIRED) {
        if let Some(hi) = HearingImpairedPreference::parse_stored(raw_hi) {
            out.hearing_impaired = hi;
        }
    }

    // OpenSubtitles key: DB row takes precedence (including explicit "" clear); else env/client fallback
    let os_key = match stored.get(KEY_OPENSUBTITLES_API_KEY) {
        Some(db_val) => db_val.trim().to_string(),
        None => fallback_os_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string(),
    };
    let os_enabled = stored
        .get(KEY_OPENSUBTITLES_ENABLED)
        .and_then(|s| parse_bool(s))
        .unwrap_or(!os_key.is_empty());
    out.opensubtitles = StoredProviderSettings {
        enabled: os_enabled,
        api_key: os_key,
    };

    // SubDL key: DB row takes precedence (including explicit "" clear); else env/client fallback
    let sd_key = match stored.get(KEY_SUBDL_API_KEY) {
        Some(db_val) => db_val.trim().to_string(),
        None => fallback_subdl_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_string(),
    };
    let sd_enabled = stored
        .get(KEY_SUBDL_ENABLED)
        .and_then(|s| parse_bool(s))
        .unwrap_or(!sd_key.is_empty());
    out.subdl = StoredProviderSettings {
        enabled: sd_enabled,
        api_key: sd_key,
    };

    out
}

pub async fn update_subtitle_settings(
    repo: &SettingsRepository,
    update: SubtitleSettingsUpdate,
    fallback_os_key: Option<&str>,
    fallback_subdl_key: Option<&str>,
) -> Result<StoredSubtitleSettings, String> {
    let mut entries = Vec::new();

    if let Some(langs) = update.preferred_languages {
        let parsed = parse_language_list(&langs)?;
        let effective = if parsed.is_empty() {
            vec!["en".to_string()]
        } else {
            parsed
        };
        entries.push((
            KEY_SUBTITLES_PREFERRED_LANGUAGES.to_string(),
            effective.join(","),
        ));
    }

    if let Some(hi) = update.hearing_impaired {
        entries.push((
            KEY_SUBTITLES_HEARING_IMPAIRED.to_string(),
            hi.as_str().to_string(),
        ));
    }

    if let Some(raw_key) = update.opensubtitles_api_key {
        let clean = validate_api_key(&raw_key, "OpenSubtitles")?;
        // If user supplies a new non-empty key without explicitly setting opensubtitles_enabled,
        // auto-enable OpenSubtitles unless they explicitly sent opensubtitles_enabled: Some(false).
        if !clean.is_empty() && update.opensubtitles_enabled.is_none() {
            let current = load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await;
            if current.opensubtitles.api_key.is_empty() && !current.opensubtitles.enabled {
                entries.push((KEY_OPENSUBTITLES_ENABLED.to_string(), "true".to_string()));
            }
        }
        entries.push((KEY_OPENSUBTITLES_API_KEY.to_string(), clean));
    }

    if let Some(enabled) = update.opensubtitles_enabled {
        entries.push((KEY_OPENSUBTITLES_ENABLED.to_string(), enabled.to_string()));
    }

    if let Some(raw_key) = update.subdl_api_key {
        let clean = validate_api_key(&raw_key, "SubDL")?;
        if !clean.is_empty() && update.subdl_enabled.is_none() {
            let current = load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await;
            if current.subdl.api_key.is_empty() && !current.subdl.enabled {
                entries.push((KEY_SUBDL_ENABLED.to_string(), "true".to_string()));
            }
        }
        entries.push((KEY_SUBDL_API_KEY.to_string(), clean));
    }

    if let Some(enabled) = update.subdl_enabled {
        entries.push((KEY_SUBDL_ENABLED.to_string(), enabled.to_string()));
    }

    if !entries.is_empty() {
        repo.set_many(&entries)
            .await
            .map_err(|e| format!("Failed to persist subtitle settings: {e}"))?;
    }

    Ok(load_subtitle_settings(repo, fallback_os_key, fallback_subdl_key).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};

    #[test]
    fn test_language_normalization_and_masking() {
        let list = parse_language_list(&["English, ara", "PT_BR", "eng", "zh-CN"]).unwrap();
        assert_eq!(list, vec!["en", "ar", "pt-br", "zh"]);

        assert!(parse_language_list(&["en; DROP TABLE"]).is_err());
        assert_eq!(mask_api_key("abcdefgh1234"), "••••1234");
        assert_eq!(mask_api_key("short"), "••••");

        let provider_dbg = format!(
            "{:?}",
            StoredProviderSettings {
                enabled: true,
                api_key: "super-secret-provider-key".to_string(),
            }
        );
        assert!(provider_dbg.contains("[REDACTED]"));
        assert!(!provider_dbg.contains("super-secret-provider-key"));

        let update_dbg = format!(
            "{:?}",
            SubtitleSettingsUpdate {
                opensubtitles_api_key: Some("os-raw-secret".to_string()),
                subdl_api_key: Some(String::new()),
                ..Default::default()
            }
        );
        assert!(update_dbg.contains("[REDACTED]"));
        assert!(!update_dbg.contains("os-raw-secret"));
    }

    #[tokio::test]
    async fn test_subtitle_settings_persistence_fallback_and_clear() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = SettingsRepository::new(pool);

        // 1. Env fallback activates provider when SQLite has no row yet
        let initial =
            load_subtitle_settings_with_env(&repo, Some("env-os-key-9988"), None).await;
        assert_eq!(initial.preferred_languages, vec!["en"]);
        assert!(initial.opensubtitles.is_active());
        assert_eq!(
            initial.to_response().opensubtitles.api_key_hint.as_deref(),
            Some("••••9988")
        );
        assert!(!initial.subdl.is_active());

        // 2. Saving SubDL key + languages + Prefer SDH persists and masks keys
        let updated = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                preferred_languages: Some(vec!["Arabic".into(), "en-US".into()]),
                hearing_impaired: Some(HearingImpairedPreference::Prefer),
                subdl_enabled: Some(true),
                subdl_api_key: Some("subdl-secret-7744".into()),
                ..Default::default()
            },
            Some("env-os-key-9988"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(updated.preferred_languages, vec!["ar", "en"]);
        assert_eq!(updated.hearing_impaired, HearingImpairedPreference::Prefer);
        assert!(updated.subdl.is_active());
        assert_eq!(
            updated.to_response().subdl.api_key_hint.as_deref(),
            Some("••••7744")
        );

        // 3. Clearing OpenSubtitles key with "" stores empty row that overrides env fallback
        let cleared = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                opensubtitles_api_key: Some(String::new()),
                ..Default::default()
            },
            None,
            None,
        )
        .await
        .unwrap();
        assert!(!cleared.opensubtitles.is_active());
        let with_env_after_clear =
            load_subtitle_settings_with_env(&repo, Some("env-os-key-9988"), None).await;
        assert!(
            with_env_after_clear.opensubtitles.api_key.is_empty(),
            "Explicit empty DB key must override env fallback"
        );

        // 4. Reject control characters in API key
        let bad = update_subtitle_settings(
            &repo,
            SubtitleSettingsUpdate {
                subdl_api_key: Some("bad\nkey".into()),
                ..Default::default()
            },
            None,
            None,
        )
        .await;
        assert!(bad.is_err());
    }
}
