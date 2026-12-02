use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query},
    http::{HeaderMap, StatusCode},
    Json,
};
use kadr_core::ast::{CardViewModel, QueryMacro, ScreenId, WidgetQueryBinding};
use kadr_core::filter_ast::CatalogFacets;
use serde::{Deserialize, Serialize};

use crate::api::access_guard::LibraryDenial;
use crate::api::screen_routes::{
    ensure_screen_access_for_user, parse_requested_target_device, resolve_canonical_screen_id,
};
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;
use crate::layout::LayoutRegistry;
use crate::resolver::WidgetResolver;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};

fn ensure_binding_library_access(
    auth_user: &AuthUser,
    binding: &WidgetQueryBinding,
    default_library_id: Option<&str>,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if let Some(lid) = default_library_id {
        if !auth_user.can_access_library(lid) {
            return Err(LibraryDenial::Forbidden.into_api_error());
        }
    }
    if let Some(ref filters) = binding.filters {
        if let Some(lid) = filters
            .library_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !auth_user.can_access_library(lid) {
                return Err(LibraryDenial::Forbidden.into_api_error());
            }
        }
    }
    if let QueryMacro::LibraryItems { ref library_id } = binding.macro_type {
        if !auth_user.can_access_library(library_id) {
            return Err(LibraryDenial::Forbidden.into_api_error());
        }
    }
    Ok(())
}

fn default_widget_limit() -> u32 {
    20
}

/// Query parameters for fetching paginated widget data.
#[derive(Debug, Deserialize)]
pub struct WidgetDataQuery {
    pub screen_id: Option<String>,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "default_widget_limit")]
    pub limit: u32,
    pub sort: Option<String>,
    pub target_device: Option<String>,
}

/// Paginated response payload for widget data queries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetDataResponse {
    pub widget_id: String,
    pub items: Vec<CardViewModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_count: Option<u64>,
}

/// Handler for `GET /api/v1/widgets/{widget_id}/data`.
/// Searches the widget binding in the scoped layout registry and resolves paginated card items.
#[allow(clippy::too_many_arguments)]
pub async fn get_widget_data(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    headers: HeaderMap,
    Path(widget_id): Path<String>,
    Query(query): Query<WidgetDataQuery>,
    Extension(registry): Extension<LayoutRegistry>,
    Extension(resolver): Extension<Arc<WidgetResolver>>,
    Extension(lib_repo): Extension<LibraryRepository>,
) -> Result<Json<WidgetDataResponse>, (StatusCode, Json<serde_json::Value>)> {
    let (target_device, explicit_device) =
        parse_requested_target_device(query.target_device.as_deref(), &headers)?;

    let access = auth_user.access_envelope(&unlocked);

    let (widget, target_screen_id) = if let Some(ref screen_id_str) = query.screen_id {
        ensure_screen_access_for_user(screen_id_str, &auth_user, &registry, &resolver, &lib_repo)
            .await?;
        let canonical_id = resolve_canonical_screen_id(screen_id_str, &registry, &lib_repo)
            .await
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    Json(serde_json::json!({ "error": "Widget not found" })),
                )
            })?;
        let screen = registry
            .resolve_scoped_screen(&canonical_id, Some(&auth_user.id), target_device)
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    Json(serde_json::json!({ "error": "Widget not found" })),
                )
            })?;
        let w = screen.widgets.into_iter().find(|w| w.id() == widget_id);
        let requested_sid: ScreenId = screen_id_str.parse().unwrap();
        (w, Some(requested_sid))
    } else {
        let mut found = None;
        let mut found_sid = None;
        let mut disallowed_match = None;

        for (sid, _) in registry.list_screens() {
            let sid_lib = resolver
                .resolve_library_id_for_screen_with_registry_for_user(&sid, &registry, &access)
                .await;
            let sid_allowed = sid_lib
                .as_deref()
                .is_none_or(|lid| auth_user.can_access_library(lid));

            let candidate_widget = registry
                .resolve_scoped_screen(&sid, Some(&auth_user.id), target_device)
                .and_then(|screen| screen.widgets.into_iter().find(|w| w.id() == widget_id))
                .or_else(|| {
                    registry
                        .get_screen(&sid)
                        .and_then(|screen| screen.widgets.into_iter().find(|w| w.id() == widget_id))
                });

            if let Some(w) = candidate_widget {
                if sid_allowed {
                    found = Some(w);
                    found_sid = Some(sid);
                    break;
                } else if disallowed_match.is_none() {
                    disallowed_match = Some((w, sid));
                }
            }
        }

        if found.is_none() {
            if let Some((w, sid)) = disallowed_match {
                found = Some(w);
                found_sid = Some(sid);
            } else if let Some(lib_prefix) = widget_id.strip_suffix("_grid") {
                if let Ok(Some(lib)) = lib_repo.get_by_id(lib_prefix).await {
                    if !auth_user.can_access_library(&lib.id) {
                        return Err(LibraryDenial::Forbidden.into_api_error());
                    }
                }
            }
        }
        (found, found_sid)
    };

    let widget = widget.ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Widget not found" })),
        )
    })?;

    let binding = widget.binding().ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Widget not found" })),
        )
    })?;

    let mut query_binding = binding.clone();
    query_binding.limit = query.limit;
    if let Some(ref sort) = query.sort {
        query_binding.sort = Some(sort.clone());
    }

    let default_library_id = if let Some(ref sid) = target_screen_id {
        resolver
            .resolve_library_id_for_screen_with_registry_for_user(sid, &registry, &access)
            .await
    } else {
        None
    };

    ensure_binding_library_access(&auth_user, &query_binding, default_library_id.as_deref())?;

    let (items, next_cursor, total_count) = resolver
        .resolve_widget_data_with_access(
            &query_binding,
            &auth_user.id,
            query.offset,
            &access,
            &unlocked,
            default_library_id.as_deref(),
        )
        .await
        .map_err(|err| {
            tracing::error!("Failed to resolve widget data: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to resolve widget data" })),
            )
        })?;

    let next_cursor_url = next_cursor.map(|cursor| {
        let mut url = format!(
            "/api/v1/widgets/{widget_id}/data?offset={cursor}&limit={}",
            query.limit
        );
        if let Some(ref sid) = query.screen_id {
            url.push_str(&format!("&screen_id={sid}"));
        }
        if let Some(ref sort) = query.sort {
            url.push_str(&format!("&sort={sort}"));
        }
        if explicit_device {
            url.push_str(&format!("&target_device={target_device}"));
        }
        url
    });

    Ok(Json(WidgetDataResponse {
        widget_id,
        items,
        next_cursor: next_cursor_url,
        total_count,
    }))
}

/// Query parameters for fetching distinct catalog facet values.
#[derive(Debug, Deserialize)]
pub struct CatalogFacetsQuery {
    pub library_id: Option<String>,
}

/// Handler for `GET /api/v1/catalog/facets`.
/// Returns distinct metadata and technical facets across visible libraries.
pub async fn get_catalog_facets(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Query(query): Query<CatalogFacetsQuery>,
    Extension(media_repo): Extension<MediaItemRepository>,
) -> Result<Json<CatalogFacets>, (StatusCode, Json<serde_json::Value>)> {
    let library_id = query
        .library_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(lid) = library_id {
        if !auth_user.can_access_library(lid) {
            return Err(LibraryDenial::Forbidden.into_api_error());
        }
    }
    let access = auth_user.access_envelope(&unlocked);
    let facets = media_repo
        .get_catalog_facets_with_access(library_id, &access)
        .await
        .map_err(|err| {
            tracing::error!("Failed to load catalog facets: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to load catalog facets" })),
            )
        })?;
    Ok(Json(facets))
}

/// Request payload for stateless live widget preview evaluation.
#[derive(Debug, Deserialize)]
pub struct WidgetPreviewRequest {
    pub binding: WidgetQueryBinding,
    pub screen_id: Option<String>,
    pub limit: Option<u32>,
}

/// Response payload for stateless live widget preview evaluation.
#[derive(Debug, Serialize, Deserialize)]
pub struct WidgetPreviewResponse {
    pub items: Vec<CardViewModel>,
    pub total_count: u64,
    pub execution_ms: u64,
}

/// Handler for `POST /api/v1/widgets/preview`.
/// Evaluates a widget query binding (including custom_query filter ASTs) without persisting layout state.
pub async fn preview_widget(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Extension(registry): Extension<LayoutRegistry>,
    Extension(resolver): Extension<Arc<WidgetResolver>>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Json(payload): Json<WidgetPreviewRequest>,
) -> Result<Json<WidgetPreviewResponse>, (StatusCode, Json<serde_json::Value>)> {
    if let Some(tree) = payload
        .binding
        .filters
        .as_ref()
        .and_then(|f| f.rule_tree.as_ref())
    {
        if let Err(err) = tree.validate() {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
            ));
        }
    }

    let mut binding = payload.binding;
    binding.limit = payload.limit.unwrap_or(10).clamp(1, 24);

    let access = auth_user.access_envelope(&unlocked);
    let default_library_id = match payload
        .screen_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sid_str) => {
            ensure_screen_access_for_user(sid_str, &auth_user, &registry, &resolver, &lib_repo)
                .await?;
            let sid: ScreenId = sid_str.parse().unwrap();
            resolver
                .resolve_library_id_for_screen_with_registry_for_user(&sid, &registry, &access)
                .await
        }
        None => None,
    };

    ensure_binding_library_access(&auth_user, &binding, default_library_id.as_deref())?;

    let started = std::time::Instant::now();
    let (items, _next_cursor, total_opt) = resolver
        .resolve_widget_data_with_access(
            &binding,
            &auth_user.id,
            0,
            &access,
            &unlocked,
            default_library_id.as_deref(),
        )
        .await
        .map_err(|err| {
            tracing::error!("Failed to preview widget query: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to preview widget query" })),
            )
        })?;
    let execution_ms = started.elapsed().as_millis() as u64;
    let total_count = total_opt.unwrap_or(items.len() as u64);

    Ok(Json(WidgetPreviewResponse {
        items,
        total_count,
        execution_ms,
    }))
}
