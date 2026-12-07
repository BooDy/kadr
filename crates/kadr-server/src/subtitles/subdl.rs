use std::borrow::Cow;
use std::path::Path;
use std::time::Duration;

use kadr_core::subtitles::{OnlineSubtitleMatch, SubtitleProvider};
use serde::Deserialize;

use crate::subtitles::online::SubtitleSearchContext;
use crate::subtitles::opensubtitles::USER_AGENT;
use crate::subtitles::settings::normalize_language_code;
use crate::subtitles::MAX_SUBTITLE_TEXT_BYTES;

pub const DEFAULT_API_BASE_URL: &str = "https://api.subdl.com/api/v1";
pub const DEFAULT_DOWNLOAD_BASE_URL: &str = "https://dl.subdl.com";
const DEFAULT_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, thiserror::Error)]
pub enum SubDLError {
    #[error("SubDL API key is not configured")]
    NotConfigured,
    #[error("Invalid SubDL file identifier: {0}")]
    InvalidFileId(String),
    #[error("HTTP request failed: {0}")]
    Http(reqwest::Error),
    #[error("SubDL API returned error (status {status}): {message}")]
    Api { status: u16, message: String },
    #[error("Failed to parse SubDL response: {0}")]
    Parse(String),
    #[error("Downloaded SubDL archive exceeds 16 MiB limit")]
    TooLarge,
}

impl From<reqwest::Error> for SubDLError {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err.without_url())
    }
}

#[derive(Clone)]
pub struct SubDLClient {
    api_key: Option<String>,
    api_base_url: String,
    download_base_url: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for SubDLClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubDLClient")
            .field("is_configured", &self.api_key.is_some())
            .field("api_base_url", &self.api_base_url)
            .field("download_base_url", &self.download_base_url)
            .finish()
    }
}

/// Validates and normalizes a SubDL download path to `/subtitle/<safe_chars>`,
/// rejecting traversal (`..`), query strings, schemes, hosts, and non-subtitle paths.
pub fn validate_subdl_path(raw: &str) -> Result<String, SubDLError> {
    let trimmed = raw.trim();
    let without_prefix = trimmed.strip_prefix("sd:").unwrap_or(trimmed);

    // Strip trusted dl.subdl.com origin only when normalizing search responses;
    // any other scheme/host or `://` is rejected.
    let rel = if let Some(rest) = without_prefix.strip_prefix("https://dl.subdl.com/") {
        format!("/{rest}")
    } else if let Some(rest) = without_prefix.strip_prefix("http://dl.subdl.com/") {
        format!("/{rest}")
    } else if without_prefix.starts_with('/') {
        without_prefix.to_string()
    } else {
        format!("/{without_prefix}")
    };

    if !rel.starts_with("/subtitle/") || rel.len() <= "/subtitle/".len() || rel.len() > 256 {
        return Err(SubDLError::InvalidFileId(
            "Path must begin with /subtitle/".to_string(),
        ));
    }
    if rel.contains("..") || rel.contains("//") || rel.ends_with('/') {
        return Err(SubDLError::InvalidFileId(
            "Path contains disallowed traversal or empty segment".to_string(),
        ));
    }
    let tail = &rel["/subtitle/".len()..];
    if !tail
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        return Err(SubDLError::InvalidFileId(
            "Path contains disallowed characters".to_string(),
        ));
    }

    Ok(rel)
}

fn to_subdl_language_code(norm_lang: &str) -> Cow<'static, str> {
    match norm_lang {
        "" | "en" => Cow::Borrowed("EN"),
        "ar" => Cow::Borrowed("AR"),
        "fr" => Cow::Borrowed("FR"),
        "es" => Cow::Borrowed("ES"),
        "de" => Cow::Borrowed("DE"),
        "ja" => Cow::Borrowed("JA"),
        "it" => Cow::Borrowed("IT"),
        "ru" => Cow::Borrowed("RU"),
        "tr" => Cow::Borrowed("TR"),
        "ko" => Cow::Borrowed("KO"),
        "hi" => Cow::Borrowed("HI"),
        "nl" => Cow::Borrowed("NL"),
        "pl" => Cow::Borrowed("PL"),
        "sv" => Cow::Borrowed("SV"),
        "da" => Cow::Borrowed("DA"),
        "no" => Cow::Borrowed("NO"),
        "fi" => Cow::Borrowed("FI"),
        "cs" => Cow::Borrowed("CS"),
        "el" => Cow::Borrowed("EL"),
        "he" => Cow::Borrowed("HE"),
        "fa" => Cow::Borrowed("FA"),
        "id" => Cow::Borrowed("ID"),
        "vi" => Cow::Borrowed("VI"),
        "th" => Cow::Borrowed("TH"),
        "ro" => Cow::Borrowed("RO"),
        "hu" => Cow::Borrowed("HU"),
        "uk" => Cow::Borrowed("UK"),
        "pt-br" => Cow::Borrowed("BR_PT"),
        "pt" => Cow::Borrowed("PT"),
        "zh-tw" => Cow::Borrowed("ZH_BG"),
        "zh" => Cow::Borrowed("ZH"),
        _ => Cow::Owned(norm_lang.to_ascii_uppercase()),
    }
}

fn from_subdl_language(raw: Option<&str>, fallback_name: Option<&str>) -> String {
    for candidate in [raw, fallback_name].into_iter().flatten() {
        let upper = candidate.trim().to_ascii_uppercase();
        if upper == "BR_PT" {
            return "pt-br".to_string();
        }
        if upper == "ZH_BG" {
            return "zh-tw".to_string();
        }
        if let Ok(Some(code)) = normalize_language_code(candidate) {
            return code;
        }
    }
    "en".to_string()
}

fn parse_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolOrInt {
        Bool(bool),
        Int(i64),
        Str(String),
    }
    match Option::<BoolOrInt>::deserialize(deserializer)? {
        Some(BoolOrInt::Bool(b)) => Ok(b),
        Some(BoolOrInt::Int(n)) => Ok(n != 0),
        Some(BoolOrInt::Str(s)) => Ok(matches!(s.trim(), "1" | "true" | "TRUE")),
        None => Ok(false),
    }
}

#[derive(Debug, Deserialize)]
struct SubDLSearchResponse {
    #[serde(default)]
    status: Option<bool>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    subtitles: Vec<SubDLSubtitleItem>,
}

#[derive(Debug, Deserialize)]
struct SubDLSubtitleItem {
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    sub_dl_link: Option<String>,
    #[serde(default, deserialize_with = "parse_bool_or_int")]
    hi: bool,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    rating: Option<f32>,
    #[serde(default)]
    download_count: Option<u32>,
    #[serde(default)]
    unpack_files: Vec<SubDLUnpackFile>,
}

#[derive(Debug, Deserialize)]
struct SubDLUnpackFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default, deserialize_with = "parse_bool_or_int")]
    hi: bool,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

impl SubDLClient {
    pub fn new(
        api_key: Option<String>,
        api_base_url: Option<String>,
        download_base_url: Option<String>,
    ) -> Self {
        let api_key = api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        let api_base_url = api_base_url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE_URL.to_string());
        let download_base_url = download_base_url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| DEFAULT_DOWNLOAD_BASE_URL.to_string());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .build()
            .unwrap_or_default();

        Self {
            api_key,
            api_base_url,
            download_base_url,
            client,
        }
    }

    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    fn normalize_response_url(&self, raw_url: &str) -> Result<String, SubDLError> {
        let trimmed = raw_url.trim();
        let stripped = if let Some(rest) = trimmed.strip_prefix(&self.download_base_url) {
            rest
        } else {
            trimmed
        };
        validate_subdl_path(stripped)
    }

    pub async fn search_with_context(
        &self,
        api_key_override: Option<&str>,
        ctx: &SubtitleSearchContext,
        languages: &[String],
    ) -> Result<Vec<OnlineSubtitleMatch>, SubDLError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref());
        let Some(api_key) = effective_key else {
            return Ok(Vec::new());
        };

        let url = format!("{}/subtitles", self.api_base_url);
        let mut params: Vec<(&str, String)> = Vec::new();
        params.push(("api_key", api_key.to_string()));
        params.push(("subs_per_page", "30".to_string()));
        params.push(("unpack", "1".to_string()));
        params.push((
            "type",
            if ctx.is_episode { "tv" } else { "movie" }.to_string(),
        ));

        if !languages.is_empty() {
            let mut codes: Vec<String> = Vec::new();
            for lang in languages {
                let norm = normalize_language_code(lang)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| lang.trim().to_ascii_lowercase());
                let code = to_subdl_language_code(&norm).into_owned();
                if !codes.contains(&code) {
                    codes.push(code);
                }
            }
            params.push(("languages", codes.join(",")));
        }

        if ctx.is_episode {
            if let Some(imdb) = ctx.parent_imdb_id.as_ref().or(ctx.imdb_id.as_ref()) {
                params.push(("imdb_id", imdb.clone()));
            } else if let Some(tmdb) = ctx.parent_tmdb_id.or(ctx.tmdb_id) {
                params.push(("tmdb_id", tmdb.to_string()));
            } else {
                params.push(("film_name", ctx.query_title.clone()));
                if let Some(y) = ctx.year {
                    params.push(("year", y.to_string()));
                }
            }
            if let Some(s) = ctx.season {
                params.push(("season_number", s.to_string()));
            }
            if let Some(ep) = ctx.episode {
                params.push(("episode_number", ep.to_string()));
            }
        } else if let Some(ref imdb) = ctx.imdb_id {
            params.push(("imdb_id", imdb.clone()));
        } else if let Some(tmdb) = ctx.tmdb_id {
            params.push(("tmdb_id", tmdb.to_string()));
        } else {
            params.push(("film_name", ctx.query_title.clone()));
            if let Some(y) = ctx.year {
                params.push(("year", y.to_string()));
            }
        }

        tracing::info!(
            title = %ctx.query_title,
            is_episode = ctx.is_episode,
            languages = ?languages,
            url = %url,
            "Searching SubDL subtitles (api_key parameter omitted)"
        );

        let resp = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .query(&params)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(SubDLError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let parsed: SubDLSearchResponse = resp
            .json()
            .await
            .map_err(|e| SubDLError::Parse(format!("Invalid SubDL JSON: {}", e.without_url())))?;

        if parsed.status == Some(false) {
            let err_msg = parsed
                .error
                .or(parsed.message)
                .unwrap_or_else(|| "SubDL returned status=false".to_string());
            let lower = err_msg.to_ascii_lowercase();
            if lower.contains("can't find")
                || lower.contains("cannot find")
                || lower.contains("not found")
                || lower.contains("no subtitle")
            {
                return Ok(Vec::new());
            }
            return Err(SubDLError::Api {
                status: 400,
                message: err_msg,
            });
        }

        let mut matches = Vec::new();
        for item in parsed.subtitles {
            let base_lang = from_subdl_language(item.lang.as_deref(), item.language.as_deref());
            if !item.unpack_files.is_empty() {
                for uf in item.unpack_files {
                    if ctx.is_episode {
                        if let (Some(ts), Some(fs)) = (ctx.season, uf.season.or(item.season)) {
                            if fs > 0 && fs != ts {
                                continue;
                            }
                        }
                        if let (Some(te), Some(fe)) = (ctx.episode, uf.episode.or(item.episode)) {
                            if fe > 0 && fe != te {
                                continue;
                            }
                        }
                    }
                    let Some(raw_url) = uf.url.as_deref() else {
                        continue;
                    };
                    let Ok(sub_path) = self.normalize_response_url(raw_url) else {
                        continue;
                    };
                    let format = uf
                        .format
                        .or_else(|| {
                            uf.name.as_deref().and_then(|n| {
                                Path::new(n)
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .map(|s| s.to_ascii_lowercase())
                            })
                        })
                        .unwrap_or_else(|| "srt".to_string());
                    let lang = if uf.language.is_some() {
                        from_subdl_language(uf.language.as_deref(), Some(&base_lang))
                    } else {
                        base_lang.clone()
                    };
                    matches.push(OnlineSubtitleMatch {
                        id: format!("sd:{sub_path}"),
                        provider: SubtitleProvider::Subdl,
                        language: lang,
                        release_name: uf
                            .name
                            .or(uf.release_name)
                            .or_else(|| item.release_name.clone())
                            .or_else(|| item.name.clone()),
                        hearing_impaired: uf.hi || item.hi,
                        format,
                        download_count: item.download_count.unwrap_or(0),
                        rating: item.rating,
                    });
                }
            } else {
                if ctx.is_episode {
                    if let (Some(ts), Some(is)) = (ctx.season, item.season) {
                        if is > 0 && is != ts {
                            continue;
                        }
                    }
                    if let (Some(te), Some(ie)) = (ctx.episode, item.episode) {
                        if ie > 0 && ie != te {
                            continue;
                        }
                    }
                }
                let Some(raw_url) = item.url.as_deref().or(item.sub_dl_link.as_deref()) else {
                    continue;
                };
                let Ok(sub_path) = self.normalize_response_url(raw_url) else {
                    continue;
                };
                matches.push(OnlineSubtitleMatch {
                    id: format!("sd:{sub_path}"),
                    provider: SubtitleProvider::Subdl,
                    language: base_lang,
                    release_name: item.release_name.or(item.name),
                    hearing_impaired: item.hi,
                    format: "srt".to_string(),
                    download_count: item.download_count.unwrap_or(0),
                    rating: item.rating,
                });
            }
        }

        Ok(matches)
    }

    pub async fn download_with_key(
        &self,
        api_key_override: Option<&str>,
        file_id: &str,
    ) -> Result<(Vec<u8>, String), SubDLError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref())
            .ok_or(SubDLError::NotConfigured)?;

        let validated_path = validate_subdl_path(file_id)?;
        let download_url = format!("{}{}", self.download_base_url, validated_path);

        tracing::info!(
            path = %validated_path,
            "Downloading SubDL subtitle archive/file (x-api-key header omitted)"
        );

        let mut resp = self
            .client
            .get(&download_url)
            .header("User-Agent", USER_AGENT)
            .header("x-api-key", effective_key)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(SubDLError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if (bytes.len() + chunk.len()) as u64 > MAX_SUBTITLE_TEXT_BYTES {
                return Err(SubDLError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }

        let file_name = Path::new(&validated_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("subtitle.zip")
            .to_string();

        Ok((bytes, file_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::{Json, Router};
    use std::collections::HashMap;

    #[test]
    fn test_validate_subdl_path_accepts_valid_and_rejects_ssrf_and_traversal() {
        assert_eq!(
            validate_subdl_path("sd:/subtitle/3197651-3213944.zip").unwrap(),
            "/subtitle/3197651-3213944.zip"
        );
        assert_eq!(
            validate_subdl_path("https://dl.subdl.com/subtitle/3197651/410101").unwrap(),
            "/subtitle/3197651/410101"
        );
        assert_eq!(
            validate_subdl_path("subtitle/3197651-3213944.zip").unwrap(),
            "/subtitle/3197651-3213944.zip"
        );

        for invalid in [
            "sd:https://evil.example/sub.zip",
            "sd:/subtitle/../../etc/passwd",
            "sd:/other/123.zip",
            "sd:/subtitle/123.zip?api_key=leak",
            "sd:/subtitle/123.zip#frag",
            "sd:/subtitle/",
            "sd:/subtitle//double.zip",
            "sd:/subtitle/trailing/",
            "sd:/subtitle/user@evil/sub.zip",
            "sd:/subtitle/win\\path.zip",
        ] {
            let err = validate_subdl_path(invalid).unwrap_err();
            assert!(
                matches!(err, SubDLError::InvalidFileId(_)),
                "Expected InvalidFileId for '{invalid}', got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn test_subdl_search_not_found_and_download_with_mock_server() {
        let app = Router::new()
            .route(
                "/api/v1/subtitles",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    assert_eq!(
                        params.get("api_key").map(String::as_str),
                        Some("subdl-test-secret-key")
                    );
                    assert_eq!(params.get("unpack").map(String::as_str), Some("1"));
                    assert_eq!(params.get("subs_per_page").map(String::as_str), Some("30"));
                    assert_eq!(params.get("languages").map(String::as_str), Some("EN,AR"));

                    if params.get("imdb_id").map(String::as_str) == Some("tt9999999") {
                        return (
                            StatusCode::OK,
                            Json(serde_json::json!({
                                "status": false,
                                "error": "can't find movie or tv"
                            })),
                        );
                    }

                    assert_eq!(params.get("type").map(String::as_str), Some("movie"));
                    assert_eq!(
                        params.get("imdb_id").map(String::as_str),
                        Some("tt1375666")
                    );

                    (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "status": true,
                            "subtitles": [
                                {
                                    "release_name": "Inception.2010.1080p.BluRay.x264-SPARKS",
                                    "lang": "AR",
                                    "url": "/subtitle/3197651-3213944.zip",
                                    "hi": 0,
                                    "rating": 9.5,
                                    "download_count": 140
                                },
                                {
                                    "release_name": "Inception.2010.Pack",
                                    "language": "English",
                                    "hi": false,
                                    "unpack_files": [
                                        {
                                            "name": "Inception.2010.1080p.SDH.ass",
                                            "hi": 1,
                                            "url": "https://dl.subdl.com/subtitle/3197651/410101"
                                        },
                                        {
                                            "name": "Malicious.srt",
                                            "url": "https://evil.example/subtitle/leak.srt"
                                        }
                                    ]
                                }
                            ]
                        })),
                    )
                }),
            )
            .route(
                "/subtitle/3197651-3213944.zip",
                get(|headers: HeaderMap| async move {
                    assert_eq!(
                        headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                        Some("subdl-test-secret-key")
                    );
                    assert_eq!(
                        headers.get("User-Agent").and_then(|v| v.to_str().ok()),
                        Some(USER_AGENT)
                    );
                    b"PK\x03\x04mock-zip-bytes".as_slice()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let api_base = format!("http://{addr}/api/v1");
        let dl_base = format!("http://{addr}");
        let client = SubDLClient::new(None, Some(api_base), Some(dl_base));

        // 1. Search with matches + unpack_files (and skipping untrusted host URL)
        let ctx = SubtitleSearchContext {
            query_title: "Inception".to_string(),
            year: Some(2010),
            imdb_id: Some("tt1375666".to_string()),
            ..Default::default()
        };
        let langs = vec!["en".to_string(), "ar".to_string()];
        let matches = client
            .search_with_context(Some("subdl-test-secret-key"), &ctx, &langs)
            .await
            .unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].id, "sd:/subtitle/3197651-3213944.zip");
        assert_eq!(matches[0].provider, SubtitleProvider::Subdl);
        assert_eq!(matches[0].language, "ar");
        assert!(!matches[0].hearing_impaired);
        assert_eq!(matches[0].format, "srt");

        assert_eq!(matches[1].id, "sd:/subtitle/3197651/410101");
        assert_eq!(matches[1].language, "en");
        assert!(matches[1].hearing_impaired);
        assert_eq!(matches[1].format, "ass");

        // 2. Search returning `status: false, error: "can't find movie or tv"` yields Ok(vec![])
        let missing_ctx = SubtitleSearchContext {
            query_title: "Nonexistent".to_string(),
            imdb_id: Some("tt9999999".to_string()),
            ..Default::default()
        };
        let empty = client
            .search_with_context(Some("subdl-test-secret-key"), &missing_ctx, &langs)
            .await
            .unwrap();
        assert!(empty.is_empty());

        // 3. Download sends x-api-key header and returns archive bytes + filename
        let (bytes, fname) = client
            .download_with_key(
                Some("subdl-test-secret-key"),
                "sd:/subtitle/3197651-3213944.zip",
            )
            .await
            .unwrap();
        assert_eq!(fname, "3197651-3213944.zip");
        assert_eq!(bytes, b"PK\x03\x04mock-zip-bytes");
    }

    #[test]
    fn test_to_subdl_language_code_preserves_unlisted_codes_and_special_mappings() {
        assert_eq!(to_subdl_language_code(""), "EN");
        assert_eq!(to_subdl_language_code("en"), "EN");
        assert_eq!(to_subdl_language_code("pt-br"), "BR_PT");
        assert_eq!(to_subdl_language_code("zh-tw"), "ZH_BG");
        assert_eq!(to_subdl_language_code("bg"), "BG");
        assert_eq!(to_subdl_language_code("sr"), "SR");
        assert_eq!(to_subdl_language_code("hr"), "HR");
        assert_eq!(to_subdl_language_code("ms"), "MS");
    }

    #[tokio::test]
    async fn test_subdl_network_error_redacts_api_key_from_error_display() {
        // Bind and immediately drop a socket so port refuses connection
        let closed_addr = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let client = SubDLClient::new(
            Some("super-secret-subdl-key-9999".to_string()),
            Some(format!("http://{closed_addr}/api/v1")),
            Some(format!("http://{closed_addr}")),
        );
        let ctx = SubtitleSearchContext {
            query_title: "Inception".to_string(),
            ..Default::default()
        };
        let err = client
            .search_with_context(None, &ctx, &["en".to_string()])
            .await
            .unwrap_err();
        let rendered = format!("{err} | {err:?}");
        assert!(
            !rendered.contains("super-secret-subdl-key-9999"),
            "Error message leaked SubDL API key: {rendered}"
        );
    }
}
