use std::path::Path;
use std::time::Duration;

use kadr_core::subtitles::{OnlineSubtitleMatch, SubtitleProvider};
use serde::{Deserialize, Serialize};

use crate::subtitles::online::SubtitleSearchContext;
use crate::subtitles::settings::normalize_language_code;
use crate::subtitles::MAX_SUBTITLE_TEXT_BYTES;

pub const DEFAULT_BASE_URL: &str = "https://api.opensubtitles.com/api/v1";
pub const USER_AGENT: &str = concat!("Kadr Media Server v", env!("CARGO_PKG_VERSION"));
const DEFAULT_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, thiserror::Error)]
pub enum OpenSubtitlesError {
    #[error("OpenSubtitles API key is not configured")]
    NotConfigured,
    #[error("HTTP request failed: {0}")]
    Http(reqwest::Error),
    #[error("OpenSubtitles API returned error (status {status}): {message}")]
    Api { status: u16, message: String },
    #[error("Failed to parse response: {0}")]
    Parse(String),
}

impl From<reqwest::Error> for OpenSubtitlesError {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err.without_url())
    }
}

#[derive(Clone)]
pub struct OpenSubtitlesClient {
    api_key: Option<String>,
    base_url: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for OpenSubtitlesClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenSubtitlesClient")
            .field("is_configured", &self.is_configured())
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Vec<SearchItem>,
}

#[derive(Debug, Deserialize)]
struct SearchItem {
    id: Option<String>,
    #[serde(default)]
    attributes: SearchAttributes,
}

#[derive(Debug, Default, Deserialize)]
struct SearchAttributes {
    language: Option<String>,
    release: Option<String>,
    hearing_impaired: Option<bool>,
    download_count: Option<u32>,
    ratings: Option<f32>,
    format: Option<String>,
    #[serde(default)]
    files: Vec<SearchFile>,
}

#[derive(Debug, Deserialize)]
struct SearchFile {
    file_id: Option<u64>,
    #[serde(default)]
    file_name: Option<String>,
}

#[derive(Debug, Serialize)]
struct DownloadRequest {
    file_id: u64,
}

#[derive(Debug, Deserialize)]
struct DownloadResponse {
    link: String,
    #[serde(default)]
    file_name: Option<String>,
}

fn parse_numeric_imdb_id(raw: &str) -> Option<String> {
    let digits = raw.trim().trim_start_matches("tt").trim_start_matches('0');
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        Some(digits.to_string())
    } else {
        None
    }
}

fn to_opensubtitles_language_code(raw: &str) -> String {
    let normalized = normalize_language_code(raw)
        .ok()
        .flatten()
        .unwrap_or_else(|| raw.trim().to_ascii_lowercase());
    match normalized.as_str() {
        "pt-br" => "pt-br".to_string(),
        "zh" => "zh-cn".to_string(),
        "zh-tw" => "zh-tw".to_string(),
        other => other.to_string(),
    }
}

fn from_opensubtitles_language(raw: Option<&str>) -> String {
    let Some(lang) = raw else {
        return String::new();
    };
    if let Ok(Some(norm)) = normalize_language_code(lang) {
        norm
    } else {
        lang.trim().to_ascii_lowercase()
    }
}

impl OpenSubtitlesClient {
    pub fn new(api_key: Option<String>, base_url: Option<String>) -> Self {
        let api_key = match api_key {
            Some(key) => {
                let trimmed = key.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                }
            }
            None => None,
        };

        let base_url = base_url
            .map(|url| url.trim().trim_end_matches('/').to_string())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .build()
            .unwrap_or_default();

        Self {
            api_key,
            base_url,
            client,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    pub fn api_key(&self) -> Option<&str> {
        self.api_key.as_deref()
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn search(
        &self,
        query: &str,
        year: Option<u32>,
        languages: &[String],
    ) -> Result<Vec<OnlineSubtitleMatch>, OpenSubtitlesError> {
        let ctx = SubtitleSearchContext {
            query_title: query.to_string(),
            year,
            ..Default::default()
        };
        let mut matches = self.search_with_context(None, &ctx, languages).await?;
        for m in &mut matches {
            if let Some(raw_id) = m.id.strip_prefix("os:") {
                m.id = raw_id.to_string();
            }
        }
        Ok(matches)
    }

    pub async fn search_with_context(
        &self,
        api_key_override: Option<&str>,
        ctx: &SubtitleSearchContext,
        languages: &[String],
    ) -> Result<Vec<OnlineSubtitleMatch>, OpenSubtitlesError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref());
        let Some(api_key) = effective_key else {
            tracing::info!("OpenSubtitles API key is not configured; skipping online search");
            return Ok(Vec::new());
        };

        let url = format!("{}/subtitles", self.base_url);
        let mut query_params: Vec<(&str, String)> = Vec::new();

        if ctx.is_episode {
            query_params.push(("type", "episode".to_string()));
            if let Some(s) = ctx.season {
                query_params.push(("season_number", s.to_string()));
            }
            if let Some(ep) = ctx.episode {
                query_params.push(("episode_number", ep.to_string()));
            }
            if let Some(parent_imdb) = ctx
                .parent_imdb_id
                .as_deref()
                .and_then(parse_numeric_imdb_id)
            {
                query_params.push(("parent_imdb_id", parent_imdb));
            } else if let Some(parent_tmdb) = ctx.parent_tmdb_id {
                query_params.push(("parent_tmdb_id", parent_tmdb.to_string()));
            } else if let Some(imdb) = ctx.imdb_id.as_deref().and_then(parse_numeric_imdb_id) {
                query_params.push(("imdb_id", imdb));
            } else if let Some(tmdb) = ctx.tmdb_id {
                query_params.push(("tmdb_id", tmdb.to_string()));
            } else {
                query_params.push(("query", ctx.query_title.clone()));
                if let Some(y) = ctx.year {
                    query_params.push(("year", y.to_string()));
                }
            }
        } else {
            query_params.push(("type", "movie".to_string()));
            if let Some(imdb) = ctx.imdb_id.as_deref().and_then(parse_numeric_imdb_id) {
                query_params.push(("imdb_id", imdb));
            } else if let Some(tmdb) = ctx.tmdb_id {
                query_params.push(("tmdb_id", tmdb.to_string()));
            } else {
                query_params.push(("query", ctx.query_title.clone()));
                if let Some(y) = ctx.year {
                    query_params.push(("year", y.to_string()));
                }
            }
        }

        if !languages.is_empty() {
            let mut codes = Vec::new();
            for lang in languages {
                let code = to_opensubtitles_language_code(lang);
                if !code.is_empty() && !codes.contains(&code) {
                    codes.push(code);
                }
            }
            if !codes.is_empty() {
                query_params.push(("languages", codes.join(",")));
            }
        }

        tracing::info!(
            title = %ctx.query_title,
            is_episode = ctx.is_episode,
            year = ?ctx.year,
            languages = ?languages,
            url = %url,
            "Searching OpenSubtitles.com subtitles (Api-Key header omitted)"
        );

        let resp = self
            .client
            .get(&url)
            .header("Api-Key", api_key)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .query(&query_params)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(OpenSubtitlesError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let search_resp: SearchResponse = resp.json().await.map_err(|e| {
            OpenSubtitlesError::Parse(format!(
                "Failed to parse OpenSubtitles search response: {}",
                e.without_url()
            ))
        })?;

        let matches = search_resp
            .data
            .into_iter()
            .filter_map(|item| {
                let first_file = item.attributes.files.first();
                let raw_id = first_file
                    .and_then(|f| f.file_id)
                    .map(|id| id.to_string())
                    .or(item.id)
                    .unwrap_or_default();
                if raw_id.is_empty() {
                    return None;
                }

                let format = item
                    .attributes
                    .format
                    .or_else(|| {
                        first_file
                            .and_then(|f| f.file_name.as_deref())
                            .and_then(|name| {
                                Path::new(name)
                                    .extension()
                                    .and_then(|ext| ext.to_str())
                                    .map(|s| s.to_ascii_lowercase())
                            })
                    })
                    .unwrap_or_else(|| "srt".to_string());

                Some(OnlineSubtitleMatch {
                    id: format!("os:{raw_id}"),
                    provider: SubtitleProvider::Opensubtitles,
                    language: from_opensubtitles_language(item.attributes.language.as_deref()),
                    release_name: item.attributes.release,
                    hearing_impaired: item.attributes.hearing_impaired.unwrap_or(false),
                    format,
                    download_count: item.attributes.download_count.unwrap_or(0),
                    rating: item.attributes.ratings,
                })
            })
            .collect();

        Ok(matches)
    }

    pub async fn download(&self, file_id: &str) -> Result<(Vec<u8>, String), OpenSubtitlesError> {
        self.download_with_key(None, file_id).await
    }

    pub async fn download_with_key(
        &self,
        api_key_override: Option<&str>,
        file_id: &str,
    ) -> Result<(Vec<u8>, String), OpenSubtitlesError> {
        let effective_key = api_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.api_key.as_deref())
            .ok_or(OpenSubtitlesError::NotConfigured)?;

        let trimmed = file_id.trim();
        let raw_id = trimmed.strip_prefix("os:").unwrap_or(trimmed);
        let numeric_id = raw_id
            .parse::<u64>()
            .map_err(|e| OpenSubtitlesError::Parse(format!("Invalid file_id '{file_id}': {e}")))?;

        let url = format!("{}/download", self.base_url);
        let request_body = DownloadRequest {
            file_id: numeric_id,
        };

        tracing::info!(
            file_id = %file_id,
            url = %url,
            "Requesting OpenSubtitles.com download link (Api-Key header omitted)"
        );

        let resp = self
            .client
            .post(&url)
            .header("Api-Key", effective_key)
            .header("User-Agent", USER_AGENT)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .json(&request_body)
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let message = resp.text().await.unwrap_or_default();
            return Err(OpenSubtitlesError::Api {
                status: status.as_u16(),
                message,
            });
        }

        let download_info: DownloadResponse = resp.json().await.map_err(|e| {
            OpenSubtitlesError::Parse(format!(
                "Failed to parse download response: {}",
                e.without_url()
            ))
        })?;

        let download_url = if download_info.link.starts_with("http://")
            || download_info.link.starts_with("https://")
        {
            download_info.link
        } else {
            format!("{}{}", self.base_url, download_info.link)
        };

        let mut file_resp = self
            .client
            .get(&download_url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await?;

        let file_status = file_resp.status();
        if !file_status.is_success() {
            let message = file_resp.text().await.unwrap_or_default();
            return Err(OpenSubtitlesError::Api {
                status: file_status.as_u16(),
                message,
            });
        }

        let file_name = download_info
            .file_name
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                Path::new(&download_url)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("subtitle.srt")
                    .to_string()
            });

        let mut bytes = Vec::new();
        while let Some(chunk) = file_resp.chunk().await? {
            if (bytes.len() + chunk.len()) as u64 > MAX_SUBTITLE_TEXT_BYTES {
                return Err(OpenSubtitlesError::Parse(
                    "Downloaded subtitle exceeds 16 MiB limit".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }

        Ok((bytes, file_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::HashMap;

    #[test]
    fn test_parse_numeric_imdb_id_and_language_mapping() {
        assert_eq!(
            parse_numeric_imdb_id("tt1375666").as_deref(),
            Some("1375666")
        );
        assert_eq!(parse_numeric_imdb_id("tt0076759").as_deref(), Some("76759"));
        assert_eq!(parse_numeric_imdb_id("1375666").as_deref(), Some("1375666"));
        assert_eq!(parse_numeric_imdb_id("tt0000"), None);
        assert_eq!(parse_numeric_imdb_id("invalid"), None);

        assert_eq!(to_opensubtitles_language_code("pt-br"), "pt-br");
        assert_eq!(to_opensubtitles_language_code("zh"), "zh-cn");
        assert_eq!(to_opensubtitles_language_code("zh-tw"), "zh-tw");
        assert_eq!(to_opensubtitles_language_code("ar"), "ar");
    }

    #[tokio::test]
    async fn test_search_with_context_and_download_with_os_prefix() {
        let app = Router::new()
            .route(
                "/subtitles",
                get(
                    |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                        assert_eq!(headers.get("Api-Key").unwrap(), "override-os-key");
                        assert_eq!(headers.get("User-Agent").unwrap(), USER_AGENT);
                        assert_eq!(params.get("type").map(String::as_str), Some("episode"));
                        assert_eq!(params.get("season_number").map(String::as_str), Some("1"));
                        assert_eq!(params.get("episode_number").map(String::as_str), Some("2"));
                        assert_eq!(
                            params.get("parent_imdb_id").map(String::as_str),
                            Some("903747")
                        );
                        assert_eq!(
                            params.get("languages").map(String::as_str),
                            Some("en,zh-cn,pt-br")
                        );

                        Json(serde_json::json!({
                            "data": [{
                                "id": "item-1",
                                "attributes": {
                                    "language": "zh-cn",
                                    "release": "Breaking.Bad.S01E02.1080p.BluRay.x264",
                                    "hearing_impaired": false,
                                    "download_count": 321,
                                    "ratings": 9.2,
                                    "files": [{
                                        "file_id": 445566,
                                        "file_name": "Breaking.Bad.S01E02.ass"
                                    }]
                                }
                            }]
                        }))
                    },
                ),
            )
            .route(
                "/download",
                post(
                    |headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
                        assert_eq!(headers.get("Api-Key").unwrap(), "override-os-key");
                        assert_eq!(body["file_id"], 445566);
                        (
                            StatusCode::OK,
                            Json(serde_json::json!({
                                "link": "/files/ep2.ass",
                                "file_name": "Breaking.Bad.S01E02.ass"
                            })),
                        )
                    },
                ),
            )
            .route(
                "/files/ep2.ass",
                get(|| async { "[Script Info]\nTitle: Ep 2\n" }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // Client constructed with None startup key; override key supplied per-request
        let client = OpenSubtitlesClient::new(None, Some(format!("http://{addr}")));
        assert_eq!(client.api_key(), None);
        assert_eq!(client.base_url(), format!("http://{addr}"));

        let ctx = SubtitleSearchContext {
            query_title: "Breaking Bad".to_string(),
            is_episode: true,
            season: Some(1),
            episode: Some(2),
            parent_imdb_id: Some("tt0903747".to_string()),
            ..Default::default()
        };
        let langs = vec!["en".to_string(), "zh".to_string(), "pt-br".to_string()];
        let results = client
            .search_with_context(Some("override-os-key"), &ctx, &langs)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "os:445566");
        assert_eq!(results[0].provider, SubtitleProvider::Opensubtitles);
        assert_eq!(results[0].language, "zh");
        assert_eq!(results[0].format, "ass");

        let (bytes, fname) = client
            .download_with_key(Some("override-os-key"), "os:445566")
            .await
            .unwrap();
        assert_eq!(fname, "Breaking.Bad.S01E02.ass");
        assert_eq!(bytes, b"[Script Info]\nTitle: Ep 2\n");
    }
}
