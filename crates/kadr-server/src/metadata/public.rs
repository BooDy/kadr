use std::collections::HashMap;
use std::time::Duration;

use kadr_core::models::MediaType;
use serde::{Deserialize, Serialize};

pub const DEFAULT_IMDB_SUGGESTION_BASE_URL: &str = "https://v3.sg.media-imdb.com/suggestion";
pub const DEFAULT_TVMAZE_BASE_URL: &str = "https://api.tvmaze.com";
pub const DEFAULT_WIKIDATA_API_URL: &str = "https://www.wikidata.org/w/api.php";
pub const DEFAULT_WIKIPEDIA_BASE_TEMPLATE: &str = "https://{lang}.wikipedia.org";
pub const PUBLIC_RESOLVER_USER_AGENT: &str = concat!(
    "KadrMediaServer/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/BooDy/kadr)"
);

const PER_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const RESOLVE_OVERALL_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicProviderUrls {
    pub imdb_suggestion_base: String,
    pub tvmaze_base: String,
    pub wikidata_api_url: String,
    pub wikipedia_base_template: String,
}

impl Default for PublicProviderUrls {
    fn default() -> Self {
        Self {
            imdb_suggestion_base: DEFAULT_IMDB_SUGGESTION_BASE_URL.to_string(),
            tvmaze_base: DEFAULT_TVMAZE_BASE_URL.to_string(),
            wikidata_api_url: DEFAULT_WIKIDATA_API_URL.to_string(),
            wikipedia_base_template: DEFAULT_WIKIPEDIA_BASE_TEMPLATE.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PublicResolvedMetadata {
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub release_year: Option<i32>,
    pub director: Option<String>,
    pub actors: Vec<String>,
    pub genres: Vec<String>,
    pub studio: Option<String>,
    pub rating: Option<f32>,
    pub imdb_id: Option<String>,
    pub tvmaze_id: Option<i64>,
}

#[derive(Clone)]
pub struct PublicMetadataResolver {
    urls: PublicProviderUrls,
    http: reqwest::Client,
}

impl Default for PublicMetadataResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl PublicMetadataResolver {
    pub fn new() -> Self {
        Self::with_urls(PublicProviderUrls::default())
    }

    pub fn with_urls(mut urls: PublicProviderUrls) -> Self {
        urls.imdb_suggestion_base = urls.imdb_suggestion_base.trim_end_matches('/').to_string();
        urls.tvmaze_base = urls.tvmaze_base.trim_end_matches('/').to_string();
        urls.wikidata_api_url = urls.wikidata_api_url.trim_end_matches('/').to_string();
        urls.wikipedia_base_template = urls
            .wikipedia_base_template
            .trim_end_matches('/')
            .to_string();

        let http = reqwest::Client::builder()
            .user_agent(PUBLIC_RESOLVER_USER_AGENT)
            .timeout(PER_REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(4))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self { urls, http }
    }

    pub fn urls(&self) -> &PublicProviderUrls {
        &self.urls
    }

    pub async fn resolve(
        &self,
        media_type: MediaType,
        title: &str,
        year: Option<i32>,
        language: &str,
    ) -> Option<PublicResolvedMetadata> {
        let is_series = match media_type {
            MediaType::Movie | MediaType::Unknown => false,
            MediaType::Show | MediaType::Anime => true,
            MediaType::Season
            | MediaType::Episode
            | MediaType::Music
            | MediaType::HomeVideos
            | MediaType::Audiobook
            | MediaType::LiveChannel => return None,
        };

        let (cleaned_title, parsed_year) = clean_lookup_title(title);
        if cleaned_title.is_empty() {
            return None;
        }
        let effective_year = year.or(parsed_year);

        match tokio::time::timeout(
            RESOLVE_OVERALL_TIMEOUT,
            self.resolve_inner(is_series, &cleaned_title, effective_year, language),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => {
                tracing::debug!(
                    title = %cleaned_title,
                    ?effective_year,
                    "Public metadata resolution timed out after 8s"
                );
                None
            }
        }
    }

    async fn resolve_inner(
        &self,
        is_series: bool,
        cleaned_title: &str,
        effective_year: Option<i32>,
        language: &str,
    ) -> Option<PublicResolvedMetadata> {
        if is_series {
            self.resolve_series(cleaned_title, effective_year, language)
                .await
        } else {
            self.resolve_movie(cleaned_title, effective_year, language)
                .await
        }
    }

    async fn resolve_movie(
        &self,
        title: &str,
        year: Option<i32>,
        language: &str,
    ) -> Option<PublicResolvedMetadata> {
        let imdb = self.query_imdb(title, year, false).await;

        let mut overview = None;
        let mut wiki_poster = None;

        if let Some(ref imdb_match) = imdb {
            if let Some(wiki) = self
                .resolve_via_wikidata_and_wikipedia(&imdb_match.imdb_id, language)
                .await
            {
                overview = wiki.overview;
                wiki_poster = wiki.poster_url;
            }
        }

        if overview.is_none() {
            if let Some(wiki) = self
                .search_wikipedia_direct(title, year, false, language)
                .await
            {
                overview = wiki.overview;
                if wiki_poster.is_none() {
                    wiki_poster = wiki.poster_url;
                }
            }
        }

        let poster_url = imdb
            .as_ref()
            .and_then(|m| m.poster_url.clone())
            .or(wiki_poster);

        if overview.is_none() && poster_url.is_none() {
            return None;
        }

        Some(PublicResolvedMetadata {
            overview,
            poster_url,
            release_year: imdb.as_ref().and_then(|m| m.release_year).or(year),
            director: None,
            actors: imdb.as_ref().map(|m| m.actors.clone()).unwrap_or_default(),
            genres: Vec::new(),
            studio: None,
            rating: None,
            imdb_id: imdb.map(|m| m.imdb_id),
            tvmaze_id: None,
        })
    }

    async fn resolve_series(
        &self,
        title: &str,
        year: Option<i32>,
        language: &str,
    ) -> Option<PublicResolvedMetadata> {
        let imdb = self.query_imdb(title, year, true).await;

        let tvmaze = if let Some(ref imdb_match) = imdb {
            match self.tvmaze_lookup_by_imdb(&imdb_match.imdb_id).await {
                Some(show) => Some(show),
                None => self.tvmaze_search_shows(title, year).await,
            }
        } else {
            self.tvmaze_search_shows(title, year).await
        };

        let mut imdb_id = imdb
            .as_ref()
            .map(|m| m.imdb_id.clone())
            .or_else(|| tvmaze.as_ref().and_then(|t| t.imdb_id.clone()));

        let mut overview = tvmaze.as_ref().and_then(|t| t.overview.clone());
        let mut poster_url = imdb
            .as_ref()
            .and_then(|m| m.poster_url.clone())
            .or_else(|| tvmaze.as_ref().and_then(|t| t.poster_url.clone()));

        if overview.is_none() || poster_url.is_none() {
            if let Some(ref id) = imdb_id {
                if let Some(wiki) = self.resolve_via_wikidata_and_wikipedia(id, language).await {
                    if overview.is_none() {
                        overview = wiki.overview;
                    }
                    if poster_url.is_none() {
                        poster_url = wiki.poster_url;
                    }
                }
            }
        }

        if overview.is_none() {
            if let Some(wiki) = self
                .search_wikipedia_direct(title, year, true, language)
                .await
            {
                overview = wiki.overview;
                if poster_url.is_none() {
                    poster_url = wiki.poster_url;
                }
            }
        }

        if overview.is_none() && poster_url.is_none() {
            return None;
        }

        let release_year = imdb
            .as_ref()
            .and_then(|m| m.release_year)
            .or_else(|| tvmaze.as_ref().and_then(|t| t.release_year))
            .or(year);

        let actors = imdb.map(|m| m.actors).unwrap_or_default();
        let genres = tvmaze
            .as_ref()
            .map(|t| t.genres.clone())
            .unwrap_or_default();
        let studio = tvmaze.as_ref().and_then(|t| t.studio.clone());
        let rating = tvmaze.as_ref().and_then(|t| t.rating);
        let tvmaze_id = tvmaze.and_then(|t| t.tvmaze_id);

        if let Some(ref id) = imdb_id {
            if !id.starts_with("tt") {
                imdb_id = None;
            }
        }

        Some(PublicResolvedMetadata {
            overview,
            poster_url,
            release_year,
            director: None,
            actors,
            genres,
            studio,
            rating,
            imdb_id,
            tvmaze_id,
        })
    }

    async fn query_imdb(
        &self,
        title: &str,
        year: Option<i32>,
        is_series: bool,
    ) -> Option<ImdbMatch> {
        let lower_title = title.to_lowercase();
        if let Some(y) = year {
            let with_year = format!("{lower_title} {y}");
            if let Some(found) = self
                .query_imdb_once(&with_year, title, year, is_series)
                .await
            {
                return Some(found);
            }
        }
        self.query_imdb_once(&lower_title, title, year, is_series)
            .await
    }

    async fn query_imdb_once(
        &self,
        raw_query: &str,
        target_title: &str,
        target_year: Option<i32>,
        is_series: bool,
    ) -> Option<ImdbMatch> {
        let url = format!(
            "{}/x/{}.json",
            self.urls.imdb_suggestion_base,
            urlencoding::encode(raw_query)
        );

        let resp = match self.http.get(&url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                tracing::debug!(status = %r.status(), %url, "IMDb suggestion returned non-success");
                return None;
            }
            Err(err) => {
                tracing::debug!(error = %err, %url, "IMDb suggestion request failed");
                return None;
            }
        };

        let parsed: RawImdbResponse = match resp.json().await {
            Ok(p) => p,
            Err(err) => {
                tracing::debug!(error = %err, %url, "Failed to parse IMDb suggestion JSON");
                return None;
            }
        };

        let target_norm = normalize_for_match(target_title);
        if target_norm.is_empty() {
            return None;
        }

        let candidates: Vec<&RawImdbItem> = parsed
            .d
            .iter()
            .filter(|item| {
                let Some(ref id) = item.id else { return false };
                let Some(ref qid) = item.qid else {
                    return false;
                };
                id.starts_with("tt") && is_allowed_imdb_qid(qid, is_series)
            })
            .collect();

        let exact_title_count = candidates
            .iter()
            .filter(|c| {
                c.l.as_deref()
                    .map(|l| normalize_for_match(l) == target_norm)
                    .unwrap_or(false)
            })
            .count();

        let mut best: Option<(i32, &RawImdbItem)> = None;

        for item in candidates {
            let Some(ref label) = item.l else { continue };
            let cand_norm = normalize_for_match(label);
            if cand_norm.is_empty() {
                continue;
            }

            let title_score = if cand_norm == target_norm {
                100
            } else if cand_norm.starts_with(&target_norm)
                || target_norm.starts_with(&cand_norm)
                || cand_norm.contains(&target_norm)
            {
                40
            } else {
                continue;
            };

            let year_score = match (target_year, item.y) {
                (Some(ty), Some(cy)) => {
                    let diff = (cy - ty).abs();
                    if diff == 0 {
                        50
                    } else if diff == 1 {
                        25
                    } else if diff == 2 {
                        5
                    } else {
                        continue;
                    }
                }
                (Some(_), None) => {
                    if cand_norm == target_norm && exact_title_count == 1 {
                        0
                    } else {
                        continue;
                    }
                }
                (None, _) => 0,
            };

            let total = title_score + year_score;
            if best.as_ref().map(|(s, _)| total > *s).unwrap_or(true) {
                best = Some((total, item));
            }
        }

        let (_, chosen) = best?;
        let imdb_id = chosen.id.clone()?;
        let poster_url = chosen
            .i
            .as_ref()
            .and_then(|img| img.image_url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let actors = chosen
            .s
            .as_deref()
            .map(|cast_str| {
                cast_str
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .take(5)
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Some(ImdbMatch {
            imdb_id,
            poster_url,
            release_year: chosen.y,
            actors,
        })
    }

    async fn tvmaze_lookup_by_imdb(&self, imdb_id: &str) -> Option<TvmazeResolved> {
        let url = format!("{}/lookup/shows", self.urls.tvmaze_base);
        let resp = match self.http.get(&url).query(&[("imdb", imdb_id)]).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                tracing::debug!(status = %r.status(), imdb_id, "TVMaze lookup returned non-success");
                return None;
            }
            Err(err) => {
                tracing::debug!(error = %err, imdb_id, "TVMaze lookup request failed");
                return None;
            }
        };

        let show: RawTvmazeShow = resp.json().await.ok()?;
        Some(convert_tvmaze_show(show))
    }

    async fn tvmaze_search_shows(&self, title: &str, year: Option<i32>) -> Option<TvmazeResolved> {
        let url = format!("{}/search/shows", self.urls.tvmaze_base);
        let resp = match self.http.get(&url).query(&[("q", title)]).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                tracing::debug!(status = %r.status(), title, "TVMaze search returned non-success");
                return None;
            }
            Err(err) => {
                tracing::debug!(error = %err, title, "TVMaze search request failed");
                return None;
            }
        };

        let hits: Vec<RawTvmazeSearchHit> = resp.json().await.ok()?;
        let target_norm = normalize_for_match(title);
        if target_norm.is_empty() {
            return None;
        }

        let mut best: Option<(i32, RawTvmazeShow)> = None;
        for hit in hits {
            let cand_norm = normalize_for_match(&hit.show.name);
            if cand_norm.is_empty() {
                continue;
            }
            let title_score = if cand_norm == target_norm {
                100
            } else if cand_norm.starts_with(&target_norm)
                || target_norm.starts_with(&cand_norm)
                || cand_norm.contains(&target_norm)
            {
                40
            } else {
                continue;
            };

            let premiered_year = hit.show.premiered.as_deref().and_then(parse_year_prefix);
            let year_score = match (year, premiered_year) {
                (Some(ty), Some(cy)) => {
                    let diff = (cy - ty).abs();
                    if diff == 0 {
                        50
                    } else if diff == 1 {
                        25
                    } else if diff == 2 {
                        5
                    } else {
                        continue;
                    }
                }
                _ => 0,
            };

            let total = title_score + year_score;
            if best.as_ref().map(|(s, _)| total > *s).unwrap_or(true) {
                best = Some((total, hit.show));
            }
        }

        best.map(|(_, show)| convert_tvmaze_show(show))
    }

    async fn resolve_via_wikidata_and_wikipedia(
        &self,
        imdb_id: &str,
        language: &str,
    ) -> Option<WikiResolved> {
        let srsearch = format!("haswbstatement:P345={imdb_id}");
        let search_resp = self
            .http
            .get(&self.urls.wikidata_api_url)
            .query(&[
                ("action", "query"),
                ("list", "search"),
                ("srsearch", srsearch.as_str()),
                ("format", "json"),
            ])
            .send()
            .await
            .ok()?;

        if !search_resp.status().is_success() {
            return None;
        }
        let search_json: RawMediaWikiQueryResponse = search_resp.json().await.ok()?;
        let qid = search_json
            .query
            .and_then(|q| q.search.into_iter().next())
            .map(|s| s.title.trim().to_string())
            .filter(|q| q.starts_with('Q'))?;

        let ent_resp = self
            .http
            .get(&self.urls.wikidata_api_url)
            .query(&[
                ("action", "wbgetentities"),
                ("ids", qid.as_str()),
                ("props", "sitelinks"),
                ("format", "json"),
            ])
            .send()
            .await
            .ok()?;

        if !ent_resp.status().is_success() {
            return None;
        }
        let ent_json: RawWikidataEntitiesResponse = ent_resp.json().await.ok()?;
        let entity = ent_json.entities.get(&qid)?;

        let lang = extract_wiki_lang(language);
        let preferred_site = format!("{lang}wiki");

        if let Some(link) = entity.sitelinks.get(&preferred_site) {
            if let Some(summary) = self.fetch_wikipedia_summary(&lang, &link.title).await {
                if summary.overview.is_some() || summary.poster_url.is_some() {
                    return Some(summary);
                }
            }
        }

        if lang != "en" {
            if let Some(link) = entity.sitelinks.get("enwiki") {
                if let Some(summary) = self.fetch_wikipedia_summary("en", &link.title).await {
                    if summary.overview.is_some() || summary.poster_url.is_some() {
                        return Some(summary);
                    }
                }
            }
        }

        None
    }

    async fn search_wikipedia_direct(
        &self,
        title: &str,
        year: Option<i32>,
        is_series: bool,
        language: &str,
    ) -> Option<WikiResolved> {
        let lang = extract_wiki_lang(language);
        let mut langs_to_try = vec![lang.clone()];
        if lang != "en" {
            langs_to_try.push("en".to_string());
        }

        let srsearch = if is_series {
            format!("{title} television series")
        } else if let Some(y) = year {
            format!("{title} {y} film")
        } else {
            format!("{title} film")
        };

        for try_lang in langs_to_try {
            let wiki_base = self.wikipedia_base_for_lang(&try_lang);
            let search_url = format!("{wiki_base}/w/api.php");
            let resp = match self
                .http
                .get(&search_url)
                .query(&[
                    ("action", "query"),
                    ("list", "search"),
                    ("srsearch", srsearch.as_str()),
                    ("srlimit", "3"),
                    ("limit", "3"),
                    ("format", "json"),
                ])
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => r,
                _ => continue,
            };

            let parsed: RawMediaWikiQueryResponse = match resp.json().await {
                Ok(p) => p,
                Err(_) => continue,
            };

            let hits = parsed.query.map(|q| q.search).unwrap_or_default();
            for hit in hits.into_iter().take(3) {
                let page_title = hit.title.trim();
                if page_title.is_empty() {
                    continue;
                }
                if let Some(raw_summary) = self
                    .fetch_raw_wikipedia_summary(&try_lang, page_title)
                    .await
                {
                    if raw_summary.page_type.as_deref() == Some("disambiguation") {
                        continue;
                    }
                    if !looks_like_film_or_series(&raw_summary) {
                        continue;
                    }
                    let resolved = summary_to_wiki_resolved(raw_summary);
                    if resolved.overview.is_some() || resolved.poster_url.is_some() {
                        return Some(resolved);
                    }
                }
            }
        }

        None
    }

    fn wikipedia_base_for_lang(&self, lang: &str) -> String {
        if self.urls.wikipedia_base_template.contains("{lang}") {
            self.urls
                .wikipedia_base_template
                .replace("{lang}", lang)
                .trim_end_matches('/')
                .to_string()
        } else {
            self.urls.wikipedia_base_template.clone()
        }
    }

    async fn fetch_wikipedia_summary(&self, lang: &str, page_title: &str) -> Option<WikiResolved> {
        let raw = self.fetch_raw_wikipedia_summary(lang, page_title).await?;
        if raw.page_type.as_deref() == Some("disambiguation") {
            return None;
        }
        Some(summary_to_wiki_resolved(raw))
    }

    async fn fetch_raw_wikipedia_summary(
        &self,
        lang: &str,
        page_title: &str,
    ) -> Option<RawWikiSummary> {
        let trimmed = page_title.trim();
        if trimmed.is_empty() {
            return None;
        }
        let wiki_base = self.wikipedia_base_for_lang(lang);
        let slug = trimmed.replace(' ', "_");
        let url = format!(
            "{wiki_base}/api/rest_v1/page/summary/{}",
            urlencoding::encode(&slug)
        );

        let resp = self.http.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        resp.json::<RawWikiSummary>().await.ok()
    }
}

pub fn clean_lookup_title(raw: &str) -> (String, Option<i32>) {
    let trimmed_raw = raw.trim();
    if trimmed_raw.is_empty() {
        return (String::new(), None);
    }

    // 1. Strip bracketed [...] noise, extract (YYYY), and strip parenthesized quality groups
    // in a single pass while tracking whether unstripped title text has real spaces.
    let mut extracted_year: Option<i32> = None;
    let mut without_noise = String::with_capacity(trimmed_raw.len());
    let mut outside_only = String::with_capacity(trimmed_raw.len());
    let mut chars = trimmed_raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '[' => {
                let mut depth = 1usize;
                for next_ch in chars.by_ref() {
                    match next_ch {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                without_noise.push(' ');
            }
            '(' => {
                let mut inner = String::new();
                let mut closed = false;
                for next_ch in chars.by_ref() {
                    if next_ch == ')' {
                        closed = true;
                        break;
                    }
                    inner.push(next_ch);
                }
                if !closed {
                    without_noise.push('(');
                    without_noise.push_str(&inner);
                    outside_only.push('(');
                    outside_only.push_str(&inner);
                    break;
                }
                let inner_trimmed = inner.trim();
                if let Some(y) = parse_year_in_range(inner_trimmed, 1888, 2100) {
                    extracted_year = Some(y);
                    without_noise.push(' ');
                } else if is_parenthesized_quality_group(inner_trimmed) {
                    without_noise.push(' ');
                } else {
                    without_noise.push('(');
                    without_noise.push_str(&inner);
                    without_noise.push(')');
                    outside_only.push('(');
                    outside_only.push_str(&inner);
                    outside_only.push(')');
                }
            }
            _ => {
                without_noise.push(ch);
                outside_only.push(ch);
            }
        }
    }

    // 2. Always expand '_' to spaces; expand '.' to spaces when unstripped title text had no internal spaces.
    let has_internal_spaces = outside_only.replace('_', " ").trim().contains(' ');
    let with_underscores_spaced = without_noise.replace('_', " ");
    let separator_expanded = if !has_internal_spaces {
        with_underscores_spaced.replace('.', " ")
    } else {
        with_underscores_spaced
            .trim()
            .trim_end_matches(|c: char| c.is_whitespace() || c == '.')
            .to_string()
    };

    // 4. Tokenize, drop trailing quality tokens and extract trailing bare year (e.g. "باب الحديد 1958").
    let mut tokens: Vec<&str> = separator_expanded.split_whitespace().collect();
    while tokens.len() > 1 {
        if let Some(last) = tokens.last() {
            if is_quality_token(last) || is_trailing_separator(last) {
                tokens.pop();
                continue;
            }
        }
        break;
    }

    if extracted_year.is_none() && tokens.len() >= 2 {
        if let Some(last) = tokens.last() {
            let clean_last = last.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if let Some(y) = parse_year_in_range(clean_last, 1888, 2035) {
                extracted_year = Some(y);
                tokens.pop();
                while tokens.len() > 1 {
                    if let Some(prev) = tokens.last() {
                        if is_trailing_separator(prev) {
                            tokens.pop();
                            continue;
                        }
                    }
                    break;
                }
            }
        }
    }

    let cleaned = tokens.join(" ");
    if cleaned.is_empty() {
        let fallback = trimmed_raw.split_whitespace().collect::<Vec<_>>().join(" ");
        (fallback, extracted_year)
    } else {
        (cleaned, extracted_year)
    }
}

pub fn strip_html_tags(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }

    // 1. Strip HTML tags, turning <br>, </p>, </div>, </li> into spaces.
    let mut no_tags = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for t in chars.by_ref() {
                if t == '>' {
                    break;
                }
                tag.push(t);
            }
            let lower = tag.trim().to_ascii_lowercase();
            if lower.starts_with("br")
                || lower.starts_with("/p")
                || lower.starts_with("/div")
                || lower.starts_with("/li")
            {
                no_tags.push(' ');
            }
        } else {
            no_tags.push(ch);
        }
    }

    // 2. Decode HTML entities in a single pass.
    let mut decoded = String::with_capacity(no_tags.len());
    let mut iter = no_tags.chars().peekable();
    while let Some(ch) = iter.next() {
        if ch == '&' {
            let mut entity = String::new();
            let mut terminated = false;
            while let Some(&next_ch) = iter.peek() {
                if next_ch == ';' {
                    iter.next();
                    terminated = true;
                    break;
                }
                if next_ch.is_whitespace() || next_ch == '&' || entity.len() >= 12 {
                    break;
                }
                entity.push(next_ch);
                iter.next();
            }

            if terminated {
                if let Some(replacement) = decode_html_entity(&entity) {
                    decoded.push_str(&replacement);
                    continue;
                }
                decoded.push('&');
                decoded.push_str(&entity);
                decoded.push(';');
            } else {
                decoded.push('&');
                decoded.push_str(&entity);
            }
        } else {
            decoded.push(ch);
        }
    }

    // 3. Collapse whitespace and trim.
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_html_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" | "AMP" => Some("&".to_string()),
        "quot" | "QUOT" => Some("\"".to_string()),
        "apos" | "APOS" => Some("'".to_string()),
        "lt" | "LT" => Some("<".to_string()),
        "gt" | "GT" => Some(">".to_string()),
        "nbsp" | "NBSP" => Some(" ".to_string()),
        "ndash" => Some("–".to_string()),
        "mdash" => Some("—".to_string()),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        }
        _ if entity.starts_with('#') => entity[1..]
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string()),
        _ => None,
    }
}

fn parse_year_in_range(s: &str, min_year: i32, max_year: i32) -> Option<i32> {
    if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<i32>()
            .ok()
            .filter(|y| (*y >= min_year) && (*y <= max_year))
    } else {
        None
    }
}

fn parse_year_prefix(date_str: &str) -> Option<i32> {
    date_str
        .trim()
        .get(..4)
        .and_then(|s| parse_year_in_range(s, 1888, 2100))
}

fn is_parenthesized_quality_group(inner: &str) -> bool {
    let primary_tokens: Vec<&str> = inner
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | ',' | '/' | ';'))
        .filter(|s| !s.is_empty())
        .collect();
    if primary_tokens.is_empty() {
        return false;
    }
    if primary_tokens.iter().any(|t| is_quality_token(t)) {
        return true;
    }
    primary_tokens
        .iter()
        .flat_map(|t| t.split('-'))
        .filter(|s| !s.is_empty())
        .any(is_quality_token)
}

fn is_quality_token(token: &str) -> bool {
    let clean = token
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .to_ascii_lowercase();
    matches!(
        clean.as_str(),
        "1080p"
            | "720p"
            | "2160p"
            | "480p"
            | "4k"
            | "uhd"
            | "bluray"
            | "blu-ray"
            | "bdrip"
            | "brrip"
            | "web-dl"
            | "webdl"
            | "webrip"
            | "hdrip"
            | "dvdrip"
            | "hdtv"
            | "x264"
            | "x265"
            | "h264"
            | "h265"
            | "hevc"
            | "aac"
            | "ac3"
            | "dts"
            | "10bit"
            | "remux"
            | "hdr"
    )
}

fn is_trailing_separator(token: &str) -> bool {
    matches!(token, "-" | "–" | "—" | ":" | ".")
}

fn normalize_for_match(input: &str) -> String {
    let mut s = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                s.push(lc);
            }
        } else {
            s.push(' ');
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_allowed_imdb_qid(qid: &str, is_series: bool) -> bool {
    let lower = qid.trim().to_ascii_lowercase();
    if is_series {
        matches!(lower.as_str(), "tvseries" | "tvminiseries")
    } else {
        matches!(lower.as_str(), "movie" | "tvmovie" | "short" | "video")
    }
}

fn extract_wiki_lang(language: &str) -> String {
    let code = language
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphabetic()) {
        code
    } else {
        "en".to_string()
    }
}

fn looks_like_film_or_series(summary: &RawWikiSummary) -> bool {
    let combined = format!(
        "{} {}",
        summary.description.as_deref().unwrap_or(""),
        summary.extract.as_deref().unwrap_or("")
    )
    .to_lowercase();

    const KEYWORDS: &[&str] = &[
        "film",
        "movie",
        "series",
        "television",
        "anime",
        "animated",
        "miniseries",
        "فيلم",
        "مسلسل",
    ];
    KEYWORDS.iter().any(|kw| combined.contains(kw))
}

fn summary_to_wiki_resolved(raw: RawWikiSummary) -> WikiResolved {
    let overview = raw
        .extract
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let poster_url = raw
        .originalimage
        .and_then(|i| i.source)
        .or_else(|| raw.thumbnail.and_then(|i| i.source))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    WikiResolved {
        overview,
        poster_url,
    }
}

fn convert_tvmaze_show(show: RawTvmazeShow) -> TvmazeResolved {
    let overview = show
        .summary
        .as_deref()
        .map(strip_html_tags)
        .filter(|s| !s.is_empty());
    let poster_url = show
        .image
        .and_then(|img| img.original.or(img.medium))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let genres = show
        .genres
        .into_iter()
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
        .collect();
    let rating = show.rating.and_then(|r| r.average).filter(|v| *v > 0.0);
    let studio = show
        .network
        .and_then(|n| non_empty_trimmed(n.name))
        .or_else(|| show.web_channel.and_then(|w| non_empty_trimmed(w.name)));
    let release_year = show.premiered.as_deref().and_then(parse_year_prefix);
    let imdb_id = show
        .externals
        .and_then(|e| e.imdb)
        .and_then(non_empty_trimmed)
        .filter(|id| id.starts_with("tt"));

    TvmazeResolved {
        tvmaze_id: Some(show.id),
        imdb_id,
        overview,
        poster_url,
        release_year,
        genres,
        studio,
        rating,
    }
}

fn non_empty_trimmed(s: String) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

#[derive(Debug, Clone)]
struct ImdbMatch {
    imdb_id: String,
    poster_url: Option<String>,
    release_year: Option<i32>,
    actors: Vec<String>,
}

#[derive(Debug, Clone)]
struct TvmazeResolved {
    tvmaze_id: Option<i64>,
    imdb_id: Option<String>,
    overview: Option<String>,
    poster_url: Option<String>,
    release_year: Option<i32>,
    genres: Vec<String>,
    studio: Option<String>,
    rating: Option<f32>,
}

#[derive(Debug, Clone)]
struct WikiResolved {
    overview: Option<String>,
    poster_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawImdbResponse {
    #[serde(default)]
    d: Vec<RawImdbItem>,
}

#[derive(Debug, Default, Deserialize)]
struct RawImdbItem {
    id: Option<String>,
    l: Option<String>,
    qid: Option<String>,
    y: Option<i32>,
    s: Option<String>,
    i: Option<RawImdbImage>,
}

#[derive(Debug, Default, Deserialize)]
struct RawImdbImage {
    #[serde(rename = "imageUrl")]
    image_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawTvmazeSearchHit {
    #[allow(dead_code)]
    score: Option<f32>,
    show: RawTvmazeShow,
}

#[derive(Debug, Default, Deserialize)]
struct RawTvmazeShow {
    id: i64,
    #[serde(default)]
    name: String,
    premiered: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    rating: Option<RawTvmazeRating>,
    network: Option<RawTvmazeNamed>,
    #[serde(rename = "webChannel")]
    web_channel: Option<RawTvmazeNamed>,
    image: Option<RawTvmazeImage>,
    summary: Option<String>,
    externals: Option<RawTvmazeExternals>,
}

#[derive(Debug, Default, Deserialize)]
struct RawTvmazeRating {
    average: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct RawTvmazeNamed {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawTvmazeImage {
    medium: Option<String>,
    original: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawTvmazeExternals {
    imdb: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawMediaWikiQueryResponse {
    query: Option<RawMediaWikiQuery>,
}

#[derive(Debug, Default, Deserialize)]
struct RawMediaWikiQuery {
    #[serde(default)]
    search: Vec<RawMediaWikiSearchItem>,
}

#[derive(Debug, Default, Deserialize)]
struct RawMediaWikiSearchItem {
    #[serde(default)]
    title: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawWikidataEntitiesResponse {
    #[serde(default)]
    entities: HashMap<String, RawWikidataEntity>,
}

#[derive(Debug, Default, Deserialize)]
struct RawWikidataEntity {
    #[serde(default)]
    sitelinks: HashMap<String, RawWikidataSitelink>,
}

#[derive(Debug, Default, Deserialize)]
struct RawWikidataSitelink {
    #[serde(default)]
    title: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawWikiSummary {
    #[serde(rename = "type")]
    page_type: Option<String>,
    #[allow(dead_code)]
    title: Option<String>,
    description: Option<String>,
    extract: Option<String>,
    thumbnail: Option<RawWikiImage>,
    originalimage: Option<RawWikiImage>,
}

#[derive(Debug, Default, Deserialize)]
struct RawWikiImage {
    source: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::{
        extract::{Path, Query},
        http::{header, HeaderMap, StatusCode, Uri},
        response::{IntoResponse, Redirect},
        routing::get,
        Json, Router,
    };
    use serde_json::json;

    use super::*;

    async fn spawn_mock_server(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            axum::serve(listener, router).await.expect("serve mock");
        });
        format!("http://{addr}")
    }

    #[test]
    fn clean_lookup_title_strips_tags_and_extracts_trailing_year() {
        assert_eq!(
            clean_lookup_title("Inception (2010) [1080p]"),
            ("Inception".to_string(), Some(2010))
        );
        assert_eq!(
            clean_lookup_title("باب الحديد 1958"),
            ("باب الحديد".to_string(), Some(1958))
        );
        assert_eq!(
            clean_lookup_title("Breaking.Bad"),
            ("Breaking Bad".to_string(), None)
        );
        assert_eq!(
            clean_lookup_title("The_Matrix_(1999)_(2160p)_[HEVC]"),
            ("The Matrix".to_string(), Some(1999))
        );
        assert_eq!(clean_lookup_title("1917"), ("1917".to_string(), None));
        assert_eq!(
            clean_lookup_title("(500) Days of Summer (2009) [BluRay]"),
            ("(500) Days of Summer".to_string(), Some(2009))
        );
        assert_eq!(
            clean_lookup_title("Mr. Robot (2015)"),
            ("Mr. Robot".to_string(), Some(2015))
        );
        assert_eq!(
            clean_lookup_title("Inception.2010.1080p.BluRay.x264"),
            ("Inception".to_string(), Some(2010))
        );
        assert_eq!(
            clean_lookup_title("Inception.(WEB-DL).2010"),
            ("Inception".to_string(), Some(2010))
        );
        assert_eq!(
            clean_lookup_title("Inception (2010) (WEB-DL 5.1)"),
            ("Inception".to_string(), Some(2010))
        );
        assert_eq!(
            clean_lookup_title("Blade Runner (1982) (Blu-Ray)"),
            ("Blade Runner".to_string(), Some(1982))
        );
    }

    #[test]
    fn parse_year_prefix_handles_multibyte_utf8_without_panicking() {
        assert_eq!(parse_year_prefix("2008-01-20"), Some(2008));
        assert_eq!(parse_year_prefix("2024年05月"), Some(2024));
        assert_eq!(parse_year_prefix("未定2026"), None);
        assert_eq!(parse_year_prefix("20—20"), None);
        assert_eq!(parse_year_prefix("قريبا"), None);
        assert_eq!(parse_year_prefix(""), None);
    }

    #[test]
    fn strip_html_tags_cleans_tvmaze_summary() {
        assert_eq!(
            strip_html_tags("<p><b>Breaking Bad</b> follows Walter &amp; Jesse.</p>"),
            "Breaking Bad follows Walter & Jesse."
        );
        assert_eq!(
            strip_html_tags(
                "<p>Line one.<br/>Line &quot;two&quot; &mdash; it&#39;s &nbsp;<i>clean</i>.</p><p>Next.</p>"
            ),
            "Line one. Line \"two\" — it's clean. Next."
        );
    }

    #[tokio::test]
    async fn resolves_movie_via_imdb_wikidata_and_wikipedia() {
        let router = Router::new()
            .route(
                "/x/{query}",
                get(|uri: Uri, headers: HeaderMap| async move {
                    let ua = headers
                        .get(header::USER_AGENT)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    assert!(
                        ua.starts_with("KadrMediaServer/0.5"),
                        "expected polite User-Agent, got {ua}"
                    );
                    if uri.path() == "/x/inception%202010.json" {
                        Json(json!({
                            "d": [
                                {
                                    "id": "tt0000001",
                                    "l": "Inception",
                                    "qid": "movie",
                                    "y": 1982,
                                    "s": "Wrong Decade Actor"
                                },
                                {
                                    "id": "tt1375666",
                                    "l": "Inception",
                                    "qid": "movie",
                                    "y": 2010,
                                    "s": "Leonardo DiCaprio, Joseph Gordon-Levitt",
                                    "i": {
                                        "imageUrl": "https://m.media-amazon.com/images/M/inception_poster.jpg",
                                        "width": 700,
                                        "height": 1037
                                    }
                                }
                            ]
                        }))
                        .into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }),
            )
            .route(
                "/wikidata/w/api.php",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    match params.get("action").map(String::as_str) {
                        Some("query")
                            if params.get("srsearch").map(String::as_str)
                                == Some("haswbstatement:P345=tt1375666") =>
                        {
                            Json(json!({
                                "query": {
                                    "search": [
                                        { "title": "Q25188" }
                                    ]
                                }
                            }))
                            .into_response()
                        }
                        Some("wbgetentities")
                            if params.get("ids").map(String::as_str) == Some("Q25188") =>
                        {
                            Json(json!({
                                "entities": {
                                    "Q25188": {
                                        "sitelinks": {
                                            "enwiki": { "title": "Inception" }
                                        }
                                    }
                                }
                            }))
                            .into_response()
                        }
                        _ => StatusCode::NOT_FOUND.into_response(),
                    }
                }),
            )
            .route(
                "/wiki/api/rest_v1/page/summary/{title}",
                get(|Path(title): Path<String>| async move {
                    if title == "Inception" {
                        Json(json!({
                            "type": "standard",
                            "title": "Inception",
                            "description": "2010 film by Christopher Nolan",
                            "extract": "Inception is a 2010 science fiction action heist film written and directed by Christopher Nolan.",
                            "originalimage": {
                                "source": "https://upload.wikimedia.org/wikipedia/en/inception.jpg"
                            }
                        }))
                        .into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }),
            );

        let base = spawn_mock_server(router).await;
        let resolver = PublicMetadataResolver::with_urls(PublicProviderUrls {
            imdb_suggestion_base: base.clone(),
            tvmaze_base: format!("{base}/tvmaze"),
            wikidata_api_url: format!("{base}/wikidata/w/api.php"),
            wikipedia_base_template: format!("{base}/wiki"),
        });

        let resolved = resolver
            .resolve(MediaType::Movie, "Inception", Some(2010), "en-US")
            .await
            .expect("should resolve movie metadata");

        assert_eq!(
            resolved.overview.as_deref(),
            Some("Inception is a 2010 science fiction action heist film written and directed by Christopher Nolan.")
        );
        assert_eq!(
            resolved.poster_url.as_deref(),
            Some("https://m.media-amazon.com/images/M/inception_poster.jpg")
        );
        assert_eq!(resolved.imdb_id.as_deref(), Some("tt1375666"));
        assert_eq!(resolved.release_year, Some(2010));
        assert_eq!(
            resolved.actors,
            vec![
                "Leonardo DiCaprio".to_string(),
                "Joseph Gordon-Levitt".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn resolves_series_via_imdb_and_tvmaze() {
        let router = Router::new()
            .route(
                "/imdb/x/{query}",
                get(|Path(query): Path<String>| async move {
                    if query == "breaking bad 2008.json" || query == "breaking bad.json" {
                        Json(json!({
                            "d": [
                                {
                                    "id": "tt0903747",
                                    "l": "Breaking Bad",
                                    "qid": "tvSeries",
                                    "y": 2008,
                                    "s": "Bryan Cranston, Aaron Paul"
                                }
                            ]
                        }))
                        .into_response()
                    } else {
                        Json(json!({ "d": [] })).into_response()
                    }
                }),
            )
            .route(
                "/tvmaze/lookup/shows",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    if params.get("imdb").map(String::as_str) == Some("tt0903747") {
                        Redirect::temporary("/tvmaze/shows/169").into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }),
            )
            .route(
                "/tvmaze/shows/169",
                get(|| async move {
                    Json(json!({
                        "id": 169,
                        "name": "Breaking Bad",
                        "premiered": "2008-01-20",
                        "genres": ["Drama", "Crime", "Thriller"],
                        "rating": { "average": 9.2 },
                        "network": { "name": "AMC" },
                        "image": {
                            "medium": "https://static.tvmaze.com/uploads/images/medium_portrait/0/2400.jpg",
                            "original": "https://static.tvmaze.com/uploads/images/original_untouched/0/2400.jpg"
                        },
                        "summary": "<p><b>Breaking Bad</b> follows protagonist Walter White, a chemistry teacher who turns to a life of crime &amp; danger.</p>",
                        "externals": { "imdb": "tt0903747" }
                    }))
                }),
            );

        let base = spawn_mock_server(router).await;
        let resolver = PublicMetadataResolver::with_urls(PublicProviderUrls {
            imdb_suggestion_base: format!("{base}/imdb"),
            tvmaze_base: format!("{base}/tvmaze"),
            wikidata_api_url: format!("{base}/wikidata/w/api.php"),
            wikipedia_base_template: format!("{base}/wiki"),
        });

        let resolved = resolver
            .resolve(MediaType::Show, "Breaking Bad", Some(2008), "en-US")
            .await
            .expect("should resolve series metadata");

        assert_eq!(
            resolved.overview.as_deref(),
            Some("Breaking Bad follows protagonist Walter White, a chemistry teacher who turns to a life of crime & danger.")
        );
        assert_eq!(
            resolved.poster_url.as_deref(),
            Some("https://static.tvmaze.com/uploads/images/original_untouched/0/2400.jpg")
        );
        assert_eq!(
            resolved.genres,
            vec![
                "Drama".to_string(),
                "Crime".to_string(),
                "Thriller".to_string()
            ]
        );
        assert_eq!(resolved.rating, Some(9.2));
        assert_eq!(resolved.studio.as_deref(), Some("AMC"));
        assert_eq!(resolved.imdb_id.as_deref(), Some("tt0903747"));
        assert_eq!(resolved.tvmaze_id, Some(169));
    }

    #[tokio::test]
    async fn falls_back_to_wikipedia_search_when_imdb_misses() {
        let router = Router::new()
            .route(
                "/imdb/x/{query}",
                get(|Path(_query): Path<String>| async move { Json(json!({ "d": [] })) }),
            )
            .route(
                "/wiki/w/api.php",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    let srsearch = params.get("srsearch").cloned().unwrap_or_default();
                    if params.get("list").map(String::as_str) == Some("search")
                        && srsearch.contains("Cairo Station")
                        && srsearch.contains("film")
                    {
                        Json(json!({
                            "query": {
                                "search": [
                                    { "title": "Cairo Station (disambiguation)" },
                                    { "title": "Cairo Station" }
                                ]
                            }
                        }))
                        .into_response()
                    } else {
                        Json(json!({ "query": { "search": [] } })).into_response()
                    }
                }),
            )
            .route(
                "/wiki/api/rest_v1/page/summary/{title}",
                get(|Path(title): Path<String>| async move {
                    match title.as_str() {
                        "Cairo_Station_(disambiguation)" => Json(json!({
                            "type": "disambiguation",
                            "title": "Cairo Station (disambiguation)",
                            "extract": "Cairo Station may refer to..."
                        }))
                        .into_response(),
                        "Cairo_Station" => Json(json!({
                            "type": "standard",
                            "title": "Cairo Station",
                            "description": "1958 Egyptian drama film directed by Youssef Chahine",
                            "extract": "Cairo Station is a 1958 Egyptian crime drama film directed by Youssef Chahine.",
                            "thumbnail": {
                                "source": "https://upload.wikimedia.org/wikipedia/en/cairo_station_poster.jpg"
                            }
                        }))
                        .into_response(),
                        _ => StatusCode::NOT_FOUND.into_response(),
                    }
                }),
            );

        let base = spawn_mock_server(router).await;
        let resolver = PublicMetadataResolver::with_urls(PublicProviderUrls {
            imdb_suggestion_base: format!("{base}/imdb"),
            tvmaze_base: format!("{base}/tvmaze"),
            wikidata_api_url: format!("{base}/wikidata/w/api.php"),
            wikipedia_base_template: format!("{base}/wiki"),
        });

        let resolved = resolver
            .resolve(MediaType::Movie, "Cairo Station", Some(1958), "en-US")
            .await
            .expect("should fall back to Wikipedia search and summary");

        assert_eq!(
            resolved.overview.as_deref(),
            Some("Cairo Station is a 1958 Egyptian crime drama film directed by Youssef Chahine.")
        );
        assert_eq!(
            resolved.poster_url.as_deref(),
            Some("https://upload.wikimedia.org/wikipedia/en/cairo_station_poster.jpg")
        );
        assert_eq!(resolved.imdb_id, None);
    }

    #[tokio::test]
    async fn series_falls_back_to_tvmaze_search_and_skips_personal_media_types() {
        let router = Router::new()
            .route(
                "/imdb/x/{query}",
                get(|Path(_query): Path<String>| async move { Json(json!({ "d": [] })) }),
            )
            .route(
                "/tvmaze/search/shows",
                get(|Query(params): Query<HashMap<String, String>>| async move {
                    if params.get("q").map(String::as_str) == Some("Severance") {
                        Json(json!([
                            {
                                "score": 0.99,
                                "show": {
                                    "id": 44933,
                                    "name": "Severance",
                                    "premiered": "2022-02-18",
                                    "genres": ["Drama", "Science-Fiction"],
                                    "rating": { "average": 8.7 },
                                    "webChannel": { "name": "Apple TV+" },
                                    "image": {
                                        "medium": "https://static.tvmaze.com/uploads/images/medium_portrait/severance.jpg"
                                    },
                                    "summary": "<p>Mark leads a team of office workers whose memories have been surgically divided.</p>",
                                    "externals": { "imdb": "tt11280740" }
                                }
                            }
                        ]))
                        .into_response()
                    } else {
                        Json(json!([])).into_response()
                    }
                }),
            );

        let base = spawn_mock_server(router).await;
        let resolver = PublicMetadataResolver::with_urls(PublicProviderUrls {
            imdb_suggestion_base: format!("{base}/imdb"),
            tvmaze_base: format!("{base}/tvmaze"),
            wikidata_api_url: format!("{base}/wikidata/w/api.php"),
            wikipedia_base_template: format!("{base}/wiki"),
        });

        assert!(resolver
            .resolve(
                MediaType::HomeVideos,
                "Family Vacation",
                Some(2022),
                "en-US"
            )
            .await
            .is_none());

        let resolved = resolver
            .resolve(MediaType::Show, "Severance (2022) [2160p]", None, "en-US")
            .await
            .expect("should resolve via TVMaze search fallback");

        assert_eq!(resolved.tvmaze_id, Some(44933));
        assert_eq!(resolved.imdb_id.as_deref(), Some("tt11280740"));
        assert_eq!(resolved.studio.as_deref(), Some("Apple TV+"));
        assert_eq!(resolved.release_year, Some(2022));
        assert_eq!(
            resolved.poster_url.as_deref(),
            Some("https://static.tvmaze.com/uploads/images/medium_portrait/severance.jpg")
        );
    }
}
