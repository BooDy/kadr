use crate::api::access_guard::verify_library_id_access;
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::{AuthUser, RequireAdmin};
use crate::events::EventBus;
use axum::{
    extract::{Extension, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use kadr_core::events::{
    NewPlaybackError, PlaybackDeliveryMode, PlaybackErrorRecord, PlaybackErrorSeverity,
    PlaybackErrorSource, PlaybackErrorStage, SystemEvent,
};
use kadr_core::models::MediaItem;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository, PlaybackErrorRepository};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PLAYBACK_ERROR_MAX_ROWS: usize = 500;
const DEDUP_WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DedupKey {
    source: PlaybackErrorSource,
    media_item_id: Option<i64>,
    session_id: Option<String>,
    hls_session_id: Option<String>,
    stage: PlaybackErrorStage,
    error_code: String,
}

pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    match input.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => input[..byte_idx].to_string(),
        None => input.to_string(),
    }
}

pub fn redact_query_tokens(input: &str) -> String {
    const CANDIDATES: [&str; 5] = [
        "unlock_tokens=",
        "unlock_token=",
        "tokens=",
        "token=",
        "unlocked=",
    ];
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let bytes = rest.as_bytes();
        let earliest = CANDIDATES
            .iter()
            .filter_map(|pat| {
                bytes
                    .windows(pat.len())
                    .position(|w| w.eq_ignore_ascii_case(pat.as_bytes()))
                    .map(|idx| (idx, *pat))
            })
            .min_by_key(|(idx, pat)| (*idx, std::cmp::Reverse(pat.len())));
        let Some((idx, pat)) = earliest else {
            break;
        };
        let key_end = idx + pat.len();
        out.push_str(&rest[..key_end]);
        let after_key = &rest[key_end..];
        let val_end = after_key
            .find(|c: char| c == '&' || c.is_whitespace() || c == '"' || c == '\'' || c == '|')
            .unwrap_or(after_key.len());
        out.push_str("[REDACTED]");
        rest = &after_key[val_end..];
    }
    out.push_str(rest);
    out
}

fn clean_opt(val: Option<String>, max_chars: usize, redact: bool) -> Option<String> {
    let raw = val?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let sanitized = if redact {
        redact_query_tokens(trimmed)
    } else {
        trimmed.to_string()
    };
    Some(truncate_chars(&sanitized, max_chars))
}

pub fn format_item_technical_summary(item: &MediaItem) -> String {
    let container = item.technical.container.as_deref().unwrap_or("unknown");
    let vcodec = item.technical.video_codec.as_deref().unwrap_or("none");
    let acodec = item.technical.audio_codec.as_deref().unwrap_or("none");
    let res = item.technical.resolution.as_deref().unwrap_or("unknown");
    format!(
        "file={} | container={} | video={} | audio={} | resolution={}",
        item.file_path.display(),
        container,
        vcodec,
        acodec,
        res
    )
}

pub struct PlaybackErrorService {
    repo: PlaybackErrorRepository,
    media_repo: MediaItemRepository,
    event_bus: Arc<EventBus>,
    dedup: Mutex<HashMap<DedupKey, Instant>>,
}

impl PlaybackErrorService {
    pub fn new(
        repo: PlaybackErrorRepository,
        media_repo: MediaItemRepository,
        event_bus: Arc<EventBus>,
    ) -> Self {
        Self {
            repo,
            media_repo,
            event_bus,
            dedup: Mutex::new(HashMap::new()),
        }
    }

    fn should_suppress(&self, key: DedupKey) -> bool {
        let now = Instant::now();
        let mut guard = self.dedup.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, ts| now.duration_since(*ts) < DEDUP_WINDOW);
        if guard.contains_key(&key) {
            return true;
        }
        guard.insert(key, now);
        false
    }

    pub async fn record(&self, mut entry: NewPlaybackError) -> Option<PlaybackErrorRecord> {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        if entry.created_at <= 0 {
            entry.created_at = now_unix;
        }

        entry.client_name = clean_opt(entry.client_name, 128, false);
        entry.driver = clean_opt(entry.driver, 128, false);
        entry.user_id = clean_opt(entry.user_id, 128, false);
        entry.username = clean_opt(entry.username, 128, false);
        entry.session_id = clean_opt(entry.session_id, 128, false);
        entry.hls_session_id = clean_opt(entry.hls_session_id, 128, false);
        entry.media_title = clean_opt(entry.media_title, 256, false);

        let normalized_code = entry.error_code.trim();
        entry.error_code = if normalized_code.is_empty() {
            "PLAYBACK_ERROR".to_string()
        } else {
            truncate_chars(normalized_code, 128)
        };

        let sanitized_msg = redact_query_tokens(entry.message.trim());
        entry.message = if sanitized_msg.is_empty() {
            entry.error_code.clone()
        } else {
            truncate_chars(&sanitized_msg, 512)
        };

        entry.details = clean_opt(entry.details, 4096, true);

        let dedup_key = DedupKey {
            source: entry.source,
            media_item_id: entry.media_item_id,
            session_id: entry.session_id.clone(),
            hls_session_id: entry.hls_session_id.clone(),
            stage: entry.stage,
            error_code: entry.error_code.clone(),
        };
        if self.should_suppress(dedup_key) {
            return None;
        }

        if let Some(item_id) = entry.media_item_id {
            if let Ok(Some(item)) = self.media_repo.get_by_id(item_id).await {
                if entry.media_title.is_none() && !item.title.trim().is_empty() {
                    entry.media_title = Some(truncate_chars(item.title.trim(), 256));
                }
                let tech_line = format_item_technical_summary(&item);
                let combined_details = match &entry.details {
                    Some(existing)
                        if existing.contains("container=") || existing.contains("file=") =>
                    {
                        existing.clone()
                    }
                    Some(existing) => format!("{tech_line}\n{existing}"),
                    None => tech_line,
                };
                entry.details = Some(truncate_chars(&combined_details, 4096));
            }
        }

        match entry.severity {
            PlaybackErrorSeverity::Error => {
                tracing::error!(
                    source = entry.source.as_str(),
                    error_code = %entry.error_code,
                    stage = entry.stage.as_str(),
                    delivery_mode = entry.delivery_mode.as_str(),
                    media_item_id = ?entry.media_item_id,
                    media_title = ?entry.media_title,
                    client_name = ?entry.client_name,
                    driver = ?entry.driver,
                    username = ?entry.username,
                    position_seconds = ?entry.position_seconds,
                    target_seconds = ?entry.target_seconds,
                    message = %entry.message,
                    "Playback error recorded"
                );
            }
            PlaybackErrorSeverity::Warning => {
                tracing::warn!(
                    source = entry.source.as_str(),
                    error_code = %entry.error_code,
                    stage = entry.stage.as_str(),
                    delivery_mode = entry.delivery_mode.as_str(),
                    media_item_id = ?entry.media_item_id,
                    media_title = ?entry.media_title,
                    client_name = ?entry.client_name,
                    driver = ?entry.driver,
                    username = ?entry.username,
                    position_seconds = ?entry.position_seconds,
                    target_seconds = ?entry.target_seconds,
                    message = %entry.message,
                    "Playback fallback/warning recorded"
                );
            }
        }

        match self
            .repo
            .insert_and_prune(&entry, PLAYBACK_ERROR_MAX_ROWS)
            .await
        {
            Ok(record) => {
                self.event_bus
                    .publish(SystemEvent::PlaybackError(Box::new(record.clone())));
                Some(record)
            }
            Err(err) => {
                tracing::error!(error = %err, "Failed to persist playback error to SQLite");
                None
            }
        }
    }

    pub async fn list(
        &self,
        severity: Option<PlaybackErrorSeverity>,
        source: Option<PlaybackErrorSource>,
        limit: usize,
    ) -> Result<Vec<PlaybackErrorRecord>, String> {
        self.repo
            .list(severity, source, limit)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn clear_all(&self) -> Result<usize, String> {
        self.repo.clear_all().await.map_err(|e| e.to_string())
    }
}

#[derive(Debug, Deserialize)]
pub struct ClientPlaybackErrorRequest {
    pub severity: Option<PlaybackErrorSeverity>,
    pub client_name: Option<String>,
    pub driver: Option<String>,
    pub media_item_id: Option<i64>,
    pub media_title: Option<String>,
    pub session_id: Option<String>,
    pub hls_session_id: Option<String>,
    pub stage: Option<PlaybackErrorStage>,
    pub delivery_mode: Option<PlaybackDeliveryMode>,
    pub position_seconds: Option<i64>,
    pub target_seconds: Option<i64>,
    pub error_code: String,
    pub message: String,
    pub details: Option<String>,
}

pub async fn report_client_playback_error(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Extension(service): Extension<Arc<PlaybackErrorService>>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Json(payload): Json<ClientPlaybackErrorRequest>,
) -> Response {
    if let Some(item_id) = payload.media_item_id {
        match media_repo.get_by_id(item_id).await {
            Ok(Some(item)) => {
                if let Err(err_resp) = verify_library_id_access(
                    &auth_user,
                    &item.library_id,
                    &unlocked,
                    &lib_repo,
                    "Media item not found",
                )
                .await
                {
                    return err_resp.into_response();
                }
            }
            Ok(None) => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(serde_json::json!({ "error": "Media item not found" })),
                )
                    .into_response();
            }
            Err(err) => {
                tracing::error!(error = %err, "Failed to load media item for playback error report");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "Database error" })),
                )
                    .into_response();
            }
        }
    }
    let entry = NewPlaybackError {
        created_at: 0,
        severity: payload.severity.unwrap_or(PlaybackErrorSeverity::Error),
        source: PlaybackErrorSource::Client,
        client_name: payload
            .client_name
            .or_else(|| Some("Unknown Client".to_string())),
        driver: payload.driver,
        user_id: Some(auth_user.id),
        username: Some(auth_user.username),
        media_item_id: payload.media_item_id,
        media_title: payload.media_title,
        session_id: payload.session_id,
        hls_session_id: payload.hls_session_id,
        stage: payload.stage.unwrap_or(PlaybackErrorStage::Start),
        delivery_mode: payload
            .delivery_mode
            .unwrap_or(PlaybackDeliveryMode::Direct),
        position_seconds: payload.position_seconds,
        target_seconds: payload.target_seconds,
        error_code: payload.error_code,
        message: payload.message,
        details: payload.details,
    };

    match service.record(entry).await {
        Some(record) => (StatusCode::CREATED, Json(record)).into_response(),
        None => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({ "deduplicated": true })),
        )
            .into_response(),
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct ListPlaybackErrorsQuery {
    pub limit: Option<usize>,
    pub severity: Option<String>,
    pub source: Option<String>,
}

pub async fn list_playback_errors(
    _admin: RequireAdmin,
    Query(query): Query<ListPlaybackErrorsQuery>,
    Extension(service): Extension<Arc<PlaybackErrorService>>,
) -> Response {
    let severity = query
        .severity
        .as_deref()
        .and_then(PlaybackErrorSeverity::from_str_opt);
    let source = query
        .source
        .as_deref()
        .and_then(PlaybackErrorSource::from_str_opt);
    let limit = query.limit.unwrap_or(100).clamp(1, 500);

    match service.list(severity, source, limit).await {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "items": items }))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
    }
}

pub async fn clear_playback_errors(
    _admin: RequireAdmin,
    Extension(service): Extension<Arc<PlaybackErrorService>>,
) -> Response {
    match service.clear_all().await {
        Ok(deleted) => (
            StatusCode::OK,
            Json(serde_json::json!({ "deleted": deleted })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::create_router;
    use crate::auth::jwt::JwtService;
    use crate::auth::rate_limiter::RateLimiter;
    use crate::playback::SessionRegistry;
    use axum::{
        body::Body,
        http::{header, Request, StatusCode},
        Router,
    };
    use http_body_util::BodyExt;
    use kadr_core::events::SystemEvent;
    use kadr_core::models::{
        Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
    };
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::{
        LibraryRepository, MediaItemRepository, PlaybackErrorRepository, PlaybackRepository,
        UserRepository,
    };
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::time::Duration;
    use tower::ServiceExt;

    #[test]
    fn truncate_chars_handles_multibyte_utf8_without_panicking() {
        assert_eq!(truncate_chars("فشل تشغيل الفيديو", 0), "");
        assert_eq!(truncate_chars("فشل تشغيل الفيديو", 3), "فشل");
        assert_eq!(
            truncate_chars("فشل تشغيل الفيديو", 100),
            "فشل تشغيل الفيديو"
        );

        let emojis = "🎬🔥💥📺🎞️";
        let truncated_emoji = truncate_chars(emojis, 3);
        assert_eq!(truncated_emoji, "🎬🔥💥");
        assert_eq!(truncated_emoji.chars().count(), 3);

        let mixed_arabic = "خطأ_🎬_".repeat(40); // 6 chars * 40 = 240 chars
        let capped_128 = truncate_chars(&mixed_arabic, 128);
        assert_eq!(capped_128.chars().count(), 128);
    }

    #[test]
    fn redact_query_tokens_scrubs_sensitive_tokens() {
        let raw = "GET http://192.168.1.10:8096/api/v1/stream/42?token=eyJhbGciOiJIUzI1NiJ9.payload.sig&unlock_token=ut_secret_99&unlocked=lib_priv_1,lib_priv_2&audio=2 failed";
        let scrubbed = redact_query_tokens(raw);
        assert_eq!(
            scrubbed,
            "GET http://192.168.1.10:8096/api/v1/stream/42?token=[REDACTED]&unlock_token=[REDACTED]&unlocked=[REDACTED]&audio=2 failed"
        );
        assert!(!scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!scrubbed.contains("ut_secret_99"));
        assert!(!scrubbed.contains("lib_priv_1"));

        let quoted =
            "src=\"/api/v1/hls/s1/master.m3u8?token=abc123\" | alt='/stream?unlocked=xyz'|end";
        assert_eq!(
            redact_query_tokens(quoted),
            "src=\"/api/v1/hls/s1/master.m3u8?token=[REDACTED]\" | alt='/stream?unlocked=[REDACTED]'|end"
        );
    }

    #[test]
    fn redact_query_tokens_handles_mixed_case_and_multibyte_utf8_prefixes() {
        let raw = "فشل التشغيل 🎬🔥 /api/v1/stream/42?TOKEN=secret_jwt&Unlock_Tokens=ut_1,ut_2&UNLOCK_TOKEN=ut_single&UnLoCkEd=priv_lib&audio=1 — خطأ";
        let scrubbed = redact_query_tokens(raw);
        assert_eq!(
            scrubbed,
            "فشل التشغيل 🎬🔥 /api/v1/stream/42?TOKEN=[REDACTED]&Unlock_Tokens=[REDACTED]&UNLOCK_TOKEN=[REDACTED]&UnLoCkEd=[REDACTED]&audio=1 — خطأ"
        );
        assert!(!scrubbed.contains("secret_jwt"));
        assert!(!scrubbed.contains("ut_1"));
        assert!(!scrubbed.contains("ut_single"));
        assert!(!scrubbed.contains("priv_lib"));
    }

    #[tokio::test]
    async fn record_resolves_media_metadata_publishes_event_and_deduplicates() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();

        let lib_repo = LibraryRepository::new(pool.clone());
        lib_repo
            .insert(&Library {
                id: "movies".to_string(),
                name: "Movies".to_string(),
                path: PathBuf::from("/media/movies"),
                paths: vec![PathBuf::from("/media/movies")],
                media_type: MediaType::Movie,
                is_private: false,
                pin_hash: None,
                created_at: 1_700_000_000,
            })
            .await
            .unwrap();

        let media_repo = MediaItemRepository::new(pool.clone());
        media_repo
            .upsert_batch(&[MediaItem {
                id: None,
                library_id: "movies".to_string(),
                item_type: MediaType::Movie,
                title: "Interstellar".to_string(),
                original_title: None,
                release_year: Some(2014),
                added_at: 1_700_000_001,
                file_path: PathBuf::from("/media/movies/Interstellar.mkv"),
                file_name: "Interstellar.mkv".to_string(),
                file_size: 4_000_000_000,
                technical: TechnicalInfo {
                    duration_seconds: 10140,
                    resolution: Some("3840x2160".to_string()),
                    video_codec: Some("hevc".to_string()),
                    audio_codec: Some("eac3".to_string()),
                    audio_channels: Some(6),
                    container: Some("mkv".to_string()),
                    audio_tracks: vec![],
                },
                metadata: MediaMetadata::default(),
                locked_fields: vec![],
            }])
            .await
            .unwrap();

        let item = media_repo.get_by_id(1).await.unwrap().expect("seeded item");
        let item_id = item.id.unwrap();

        let repo = PlaybackErrorRepository::new(pool.clone());
        let event_bus = Arc::new(EventBus::default_bus());
        let mut rx = event_bus.subscribe();
        let service = PlaybackErrorService::new(repo.clone(), media_repo, event_bus);

        let long_client = "تلفاز_🎬_".repeat(30); // > 128 chars
        let entry = NewPlaybackError {
            created_at: 0,
            severity: PlaybackErrorSeverity::Warning,
            source: PlaybackErrorSource::Client,
            client_name: Some(long_client),
            driver: Some("  Tizen AVPlay  ".to_string()),
            user_id: Some("u1".to_string()),
            username: Some("boody".to_string()),
            media_item_id: Some(item_id),
            media_title: None,
            session_id: Some("sess-42".to_string()),
            hls_session_id: None,
            stage: PlaybackErrorStage::Seek,
            delivery_mode: PlaybackDeliveryMode::Direct,
            position_seconds: Some(120),
            target_seconds: Some(1800),
            error_code: "   ".to_string(),
            message:
                "Direct seek failed on /api/v1/stream/1?token=super_secret_jwt&unlock_token=pin_tok"
                    .to_string(),
            details: Some(
                "avplay_err=PLAYER_ERROR_SEEK_FAILED url=/stream?unlocked=priv_lib".to_string(),
            ),
        };

        let recorded = service
            .record(entry.clone())
            .await
            .expect("first record should persist");
        assert!(recorded.created_at > 0);
        assert_eq!(recorded.error_code, "PLAYBACK_ERROR");
        assert_eq!(recorded.media_title.as_deref(), Some("Interstellar"));
        assert_eq!(recorded.driver.as_deref(), Some("Tizen AVPlay"));
        assert_eq!(
            recorded.client_name.as_deref().unwrap().chars().count(),
            128
        );
        assert!(recorded.message.contains("token=[REDACTED]"));
        assert!(recorded.message.contains("unlock_token=[REDACTED]"));
        assert!(!recorded.message.contains("super_secret_jwt"));
        assert!(!recorded.message.contains("pin_tok"));

        let details = recorded.details.as_deref().expect("details populated");
        assert!(details.starts_with(
            "file=/media/movies/Interstellar.mkv | container=mkv | video=hevc | audio=eac3 | resolution=3840x2160\n"
        ));
        assert!(details.contains("unlocked=[REDACTED]"));
        assert!(!details.contains("priv_lib"));

        let published = rx.try_recv().expect("SSE event should be published");
        assert_eq!(
            published,
            SystemEvent::PlaybackError(Box::new(recorded.clone()))
        );

        // Immediate identical call within 5s window should be deduplicated
        let duplicate = service.record(entry.clone()).await;
        assert!(duplicate.is_none());
        assert!(rx.try_recv().is_err());
        assert_eq!(repo.list(None, None, 100).await.unwrap().len(), 1);

        // Distinct stage should not be suppressed
        let mut distinct_stage = entry;
        distinct_stage.stage = PlaybackErrorStage::Midstream;
        distinct_stage.error_code = "PLAYER_ERROR_CONNECTION_FAILED".to_string();
        let second = service.record(distinct_stage).await;
        assert!(second.is_some());
        assert_eq!(repo.list(None, None, 100).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn record_never_panics_when_sqlite_write_fails() {
        // Pool without migrations -> playback_errors table does not exist
        let broken_pool = create_in_memory_pool().unwrap();
        let repo = PlaybackErrorRepository::new(broken_pool.clone());
        let media_repo = MediaItemRepository::new(broken_pool);
        let event_bus = Arc::new(EventBus::default_bus());
        let service = PlaybackErrorService::new(repo, media_repo, event_bus);

        let res = service
            .record(NewPlaybackError {
                created_at: 1_700_000_000,
                severity: PlaybackErrorSeverity::Error,
                source: PlaybackErrorSource::Server,
                client_name: None,
                driver: None,
                user_id: None,
                username: None,
                media_item_id: None,
                media_title: None,
                session_id: None,
                hls_session_id: Some("hls-1".to_string()),
                stage: PlaybackErrorStage::Start,
                delivery_mode: PlaybackDeliveryMode::Hls,
                position_seconds: None,
                target_seconds: None,
                error_code: "FFMPEG_EXIT".to_string(),
                message: "ffmpeg exited with code 1".to_string(),
                details: None,
            })
            .await;

        assert!(res.is_none());
    }

    struct TestRouterEnv {
        app: Router,
        repo: PlaybackErrorRepository,
        standard_token: String,
        admin_token: String,
    }

    async fn setup_test_router() -> TestRouterEnv {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();

        let user_repo = UserRepository::new(pool.clone());
        let playback_repo = PlaybackRepository::new(pool.clone());
        let media_repo = MediaItemRepository::new(pool.clone());
        let lib_repo = LibraryRepository::new(pool.clone());
        let repo = PlaybackErrorRepository::new(pool);

        let standard_user = User {
            id: "user-std-1".to_string(),
            username: "viewer".to_string(),
            pin_hash: "unused".to_string(),
            role: UserRole::Standard,
            created_at: 1_700_000_000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: Default::default(),
            allowed_library_ids: Vec::new(),
        };
        let admin_user = User {
            id: "user-adm-1".to_string(),
            username: "admin".to_string(),
            pin_hash: "unused".to_string(),
            role: UserRole::Admin,
            created_at: 1_700_000_000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: Default::default(),
            allowed_library_ids: Vec::new(),
        };
        user_repo.create(&standard_user).await.unwrap();
        user_repo.create(&admin_user).await.unwrap();

        let jwt_svc = JwtService::new("test-secret-key-for-playback-errors", 3600);
        let standard_token = jwt_svc.generate_token(&standard_user).unwrap();
        let admin_token = jwt_svc.generate_token(&admin_user).unwrap();

        let limiter = RateLimiter::new(10, Duration::from_secs(60), Duration::from_secs(60));
        let session_registry = Arc::new(SessionRegistry::new());

        let app = create_router(
            user_repo,
            playback_repo,
            media_repo,
            lib_repo,
            jwt_svc,
            limiter,
            session_registry,
        );

        TestRouterEnv {
            app,
            repo,
            standard_token,
            admin_token,
        }
    }

    async fn response_json(resp: Response) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn post_playback_errors_auth_create_and_deduplicate() {
        let env = setup_test_router().await;

        let payload = json!({
            "severity": "warning",
            "client_name": "Kadr Tizen",
            "driver": "Tizen AVPlay",
            "session_id": "sess-abc",
            "stage": "seek",
            "delivery_mode": "direct",
            "position_seconds": 45,
            "target_seconds": 900,
            "error_code": "DIRECT_SEEK_HLS_FALLBACK",
            "message": "Seek failed on /api/v1/stream/9?token=jwt_secret_val"
        });

        // 1. Unauthenticated -> 401
        let unauth_resp = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/errors")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

        // 2. Standard user -> 201 Created
        let create_resp = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/errors")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", env.standard_token),
                    )
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created_body = response_json(create_resp).await;
        assert_eq!(created_body["source"], "client");
        assert_eq!(created_body["severity"], "warning");
        assert_eq!(created_body["user_id"], "user-std-1");
        assert_eq!(created_body["username"], "viewer");
        assert_eq!(created_body["error_code"], "DIRECT_SEEK_HLS_FALLBACK");
        assert_eq!(
            created_body["message"],
            "Seek failed on /api/v1/stream/9?token=[REDACTED]"
        );

        // 3. Immediate duplicate -> 202 Accepted {"deduplicated": true}
        let dup_resp = env
            .app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/errors")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", env.standard_token),
                    )
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dup_resp.status(), StatusCode::ACCEPTED);
        let dup_body = response_json(dup_resp).await;
        assert_eq!(dup_body, json!({ "deduplicated": true }));
    }

    #[tokio::test]
    async fn system_playback_errors_list_and_clear_enforce_admin_and_filters() {
        let env = setup_test_router().await;

        // Seed 1 client warning via POST
        let post_resp = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/playback/errors")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", env.standard_token),
                    )
                    .body(Body::from(
                        json!({
                            "severity": "warning",
                            "error_code": "CLIENT_WARN_1",
                            "message": "Fallback to HLS"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(post_resp.status(), StatusCode::CREATED);

        // Standard user forbidden on GET
        let std_get = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/system/playback-errors")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", env.standard_token),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(std_get.status(), StatusCode::FORBIDDEN);

        // Standard user forbidden on DELETE
        let std_del = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/system/playback-errors")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {}", env.standard_token),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(std_del.status(), StatusCode::FORBIDDEN);

        // Admin DELETE clears the 1 item -> {"deleted": 1}
        let admin_del_one = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/system/playback-errors")
                    .header(header::AUTHORIZATION, format!("Bearer {}", env.admin_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_del_one.status(), StatusCode::OK);
        assert_eq!(response_json(admin_del_one).await, json!({ "deleted": 1 }));

        // Seed 1 client warning + 1 server error to verify query filtering
        env.repo
            .insert_and_prune(
                &NewPlaybackError {
                    created_at: 1_700_000_100,
                    severity: PlaybackErrorSeverity::Warning,
                    source: PlaybackErrorSource::Client,
                    client_name: Some("Web".to_string()),
                    driver: Some("HTML5".to_string()),
                    user_id: Some("user-std-1".to_string()),
                    username: Some("viewer".to_string()),
                    media_item_id: None,
                    media_title: None,
                    session_id: None,
                    hls_session_id: None,
                    stage: PlaybackErrorStage::Seek,
                    delivery_mode: PlaybackDeliveryMode::Direct,
                    position_seconds: None,
                    target_seconds: None,
                    error_code: "CLIENT_SEEK_WARN".to_string(),
                    message: "Seek fallback".to_string(),
                    details: None,
                },
                PLAYBACK_ERROR_MAX_ROWS,
            )
            .await
            .unwrap();
        env.repo
            .insert_and_prune(
                &NewPlaybackError {
                    created_at: 1_700_000_200,
                    severity: PlaybackErrorSeverity::Error,
                    source: PlaybackErrorSource::Server,
                    client_name: None,
                    driver: Some("ffmpeg".to_string()),
                    user_id: None,
                    username: None,
                    media_item_id: Some(77),
                    media_title: Some("Dune".to_string()),
                    session_id: None,
                    hls_session_id: Some("hls-99".to_string()),
                    stage: PlaybackErrorStage::Midstream,
                    delivery_mode: PlaybackDeliveryMode::Hls,
                    position_seconds: Some(300),
                    target_seconds: None,
                    error_code: "HLS_TRANSCODE_FAILED".to_string(),
                    message: "FFmpeg exited unexpectedly".to_string(),
                    details: None,
                },
                PLAYBACK_ERROR_MAX_ROWS,
            )
            .await
            .unwrap();

        // Admin GET unfiltered -> 2 items
        let all_resp = env
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/system/playback-errors")
                    .header(header::AUTHORIZATION, format!("Bearer {}", env.admin_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(all_resp.status(), StatusCode::OK);
        let all_json = response_json(all_resp).await;
        assert_eq!(all_json["items"].as_array().unwrap().len(), 2);

        // Admin GET filtered by severity=error&source=server -> 1 item (HLS_TRANSCODE_FAILED)
        let filtered_resp = env
            .app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/system/playback-errors?severity=error&source=server&limit=10")
                    .header(header::AUTHORIZATION, format!("Bearer {}", env.admin_token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(filtered_resp.status(), StatusCode::OK);
        let filtered_json = response_json(filtered_resp).await;
        let items = filtered_json["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["error_code"], "HLS_TRANSCODE_FAILED");
    }
}
