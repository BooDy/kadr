use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Extension;
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use futures::stream::Stream;
use kadr_core::ast::ScreenId;
use kadr_core::events::{SystemEvent, TelemetrySnapshot};
use kadr_core::models::UserRole;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository, PlaylistRepository};
use tokio::sync::broadcast::error::RecvError;

use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::{AuthUser, RequireAdmin};
use crate::events::EventBus;
use crate::layout::LayoutRegistry;
use crate::resolver::WidgetResolver;
use crate::telemetry::TelemetryCollector;

#[derive(Clone)]
struct EventFilterDeps {
    media_repo: Option<MediaItemRepository>,
    lib_repo: Option<LibraryRepository>,
    registry: Option<LayoutRegistry>,
    resolver: Option<Arc<WidgetResolver>>,
    playlist_repo: Option<PlaylistRepository>,
}

async fn should_deliver_event(
    user: &AuthUser,
    system_event: &SystemEvent,
    deps: &EventFilterDeps,
) -> bool {
    match system_event {
        SystemEvent::LibraryUpdated { library_id, .. } => user.can_access_library(library_id),
        SystemEvent::PlaybackError(_)
        | SystemEvent::SystemTelemetry(_)
        | SystemEvent::PluginError { .. } => user.role == UserRole::Admin,
        SystemEvent::SessionSynced { user_id, .. }
        | SystemEvent::FavoriteUpdated { user_id, .. } => {
            user.role == UserRole::Admin || user_id == &user.id
        }
        SystemEvent::LayoutChanged {
            screen_id, user_id, ..
        } => {
            if let Some(uid) = user_id {
                if user.role != UserRole::Admin && uid != &user.id {
                    return false;
                }
            }
            if user.role == UserRole::Admin || user.allowed_library_ids.is_none() {
                return true;
            }
            if user.can_access_library(screen_id) {
                return true;
            }
            let parsed_id: ScreenId = screen_id.parse().unwrap();
            if parsed_id == ScreenId::Home {
                return true;
            }

            if let Some(ref lr) = deps.lib_repo {
                if let Ok(Some(lib)) = lr.get_by_id(screen_id).await {
                    if !user.can_access_library(&lib.id) {
                        return false;
                    }
                } else if let Ok(libs) = lr.get_all().await {
                    if let Some(lib) = libs
                        .iter()
                        .find(|l| l.id == *screen_id || l.name.eq_ignore_ascii_case(screen_id))
                    {
                        if !user.can_access_library(&lib.id) {
                            return false;
                        }
                    }
                }
            }

            let access = user.access_envelope(&UnlockedLibraries::default());
            match (&deps.resolver, &deps.registry) {
                (Some(res), Some(reg)) => {
                    if let Some(lib_id) = res
                        .resolve_library_id_for_screen_with_registry_for_user(
                            &parsed_id, reg, &access,
                        )
                        .await
                    {
                        if !user.can_access_library(&lib_id) {
                            return false;
                        }
                    }
                }
                (Some(res), None) => {
                    if let Some(lib_id) = res
                        .resolve_library_id_for_screen_for_user(&parsed_id, &access)
                        .await
                    {
                        if !user.can_access_library(&lib_id) {
                            return false;
                        }
                    }
                }
                (None, _) if deps.lib_repo.is_none() => {
                    return false;
                }
                _ => {}
            }

            true
        }
        SystemEvent::SubtitleDownloaded { item_id, .. } => {
            if user.role == UserRole::Admin || user.allowed_library_ids.is_none() {
                true
            } else if let Some(ref repo) = deps.media_repo {
                match repo.get_by_id(*item_id).await {
                    Ok(Some(item)) => user.can_access_library(&item.library_id),
                    _ => false,
                }
            } else {
                false
            }
        }
        SystemEvent::PlaylistUpdated {
            playlist_id,
            user_id,
            ..
        } => {
            if user.role == UserRole::Admin || user_id == &user.id {
                true
            } else if let Some(ref repo) = deps.playlist_repo {
                matches!(
                    repo.get_playlist_raw(playlist_id).await,
                    Ok(Some((pl, _))) if pl.is_public
                )
            } else {
                false
            }
        }
    }
}

/// Handler for `GET /api/v1/events`.
///
/// SSE endpoint that streams real-time system events to connected clients.
/// When an authenticated `AuthUser` is present (`Authorization` header or `?token=`),
/// enforces per-user and library-RBAC filtering across domain events and restricts
/// `PlaybackError`, `SystemTelemetry`, and `PluginError` events to admins.
pub async fn stream_events(
    auth_user: Option<AuthUser>,
    Extension(event_bus): Extension<Arc<EventBus>>,
    media_repo: Option<Extension<MediaItemRepository>>,
    lib_repo: Option<Extension<LibraryRepository>>,
    registry: Option<Extension<LayoutRegistry>>,
    resolver: Option<Extension<Arc<WidgetResolver>>>,
    playlist_repo: Option<Extension<PlaylistRepository>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = event_bus.subscribe();
    let deps = EventFilterDeps {
        media_repo: media_repo.map(|Extension(r)| r),
        lib_repo: lib_repo.map(|Extension(r)| r),
        registry: registry.map(|Extension(r)| r),
        resolver: resolver.map(|Extension(r)| r),
        playlist_repo: playlist_repo.map(|Extension(r)| r),
    };

    let stream = futures::stream::unfold(
        (rx, auth_user, deps),
        |(mut rx, auth_user, deps)| async move {
            loop {
                match rx.recv().await {
                    Ok(system_event) => {
                        if let Some(ref user) = auth_user {
                            if !should_deliver_event(user, &system_event, &deps).await {
                                continue;
                            }
                        }

                        let sse_event = match Event::default()
                            .event(system_event.event_type())
                            .json_data(&system_event)
                        {
                            Ok(evt) => evt,
                            Err(e) => {
                                tracing::error!(
                                    "Failed to serialize system event to SSE JSON: {e}"
                                );
                                continue;
                            }
                        };
                        return Some((Ok(sse_event), (rx, auth_user, deps)));
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!("SSE subscriber lagged behind, skipped {skipped} events");
                        continue;
                    }
                    Err(RecvError::Closed) => {
                        tracing::debug!("EventBus channel closed, terminating SSE stream");
                        return None;
                    }
                }
            }
        },
    );

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

/// Handler for `GET /api/v1/system/telemetry`.
///
/// Protected admin REST endpoint that returns point-in-time system health and telemetry metrics.
/// Requires admin role (Bearer token or `?token=` query parameter).
pub async fn get_telemetry(
    _admin: RequireAdmin,
    Extension(collector): Extension<Arc<TelemetryCollector>>,
) -> (StatusCode, Json<TelemetrySnapshot>) {
    let snapshot = collector.collect_snapshot().await;
    (StatusCode::OK, Json(snapshot))
}
