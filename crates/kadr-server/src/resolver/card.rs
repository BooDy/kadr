use std::time::{SystemTime, UNIX_EPOCH};

use kadr_core::ast::CardViewModel;
use kadr_core::models::{MediaItem, MediaType, PlaybackState, WatchState};

use crate::api::unlock_token::UnlockedLibraries;

/// Normalizes a `MediaItem` and optional `PlaybackState` into a client-ready `CardViewModel`.
pub fn to_card_view_model(item: &MediaItem, playback: Option<&PlaybackState>) -> CardViewModel {
    to_card_view_model_with_favorite(item, playback, false)
}

/// Normalizes a `MediaItem`, optional `PlaybackState`, favorite status, and unlocked private
/// library tokens into a `CardViewModel` with decorated private artwork URLs when applicable.
pub fn to_card_view_model_with_access(
    item: &MediaItem,
    playback: Option<&PlaybackState>,
    is_favorite: bool,
    unlocked: &UnlockedLibraries,
) -> CardViewModel {
    let mut card = to_card_view_model_with_favorite(item, playback, is_favorite);
    card.poster_url = card
        .poster_url
        .map(|u| unlocked.decorate_private_asset_url(&item.library_id, u));
    card.backdrop_url = card
        .backdrop_url
        .map(|u| unlocked.decorate_private_asset_url(&item.library_id, u));
    card
}

/// Normalizes a `MediaItem`, optional `PlaybackState`, and favorite status into a `CardViewModel`.
pub fn to_card_view_model_with_favorite(
    item: &MediaItem,
    playback: Option<&PlaybackState>,
    is_favorite: bool,
) -> CardViewModel {
    let id = item.id.unwrap_or(0);
    let title = item.title.clone();

    // Subtitle normalization:
    // If Episode: check series_title, season, episode. Format e.g. "S01E02" or "S01E02 - Title".
    // Else (Movie/Video): format "{year} • {resolution}" or "{year}".
    let subtitle = match item.item_type {
        MediaType::Episode => {
            let ep_code = match (item.metadata.season, item.metadata.episode) {
                (Some(s), Some(e)) => Some(format!("S{:02}E{:02}", s, e)),
                (Some(s), None) => Some(format!("S{:02}", s)),
                (None, Some(e)) => Some(format!("E{:02}", e)),
                (None, None) => None,
            };

            let series_opt = item
                .metadata
                .series_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match (series_opt, ep_code) {
                (Some(series), Some(code)) => Some(format!("{code} - {series}")),
                (None, Some(code)) => Some(code),
                (Some(series), None) => Some(series.to_string()),
                (None, None) => None,
            }
        }
        _ => {
            let year = item.release_year;
            let resolution = item
                .technical
                .resolution
                .as_deref()
                .filter(|r| !r.trim().is_empty());

            match (year, resolution) {
                (Some(y), Some(r)) => Some(format!("{y} • {r}")),
                (Some(y), None) => Some(format!("{y}")),
                (None, Some(r)) => Some(r.to_string()),
                (None, None) => None,
            }
        }
    };

    let poster_url = item
        .metadata
        .poster_path
        .as_ref()
        .filter(|p| !p.trim().is_empty())
        .map(
            |_| match kadr_core::models::poster_rev_value(&item.metadata) {
                Some(rev) => format!("/api/v1/artwork/{id}/poster?v={rev}"),
                None => format!("/api/v1/artwork/{id}/poster"),
            },
        );
    let poster_is_placeholder =
        poster_url.is_some() && kadr_core::models::is_placeholder_poster(item);

    let backdrop_url = item
        .metadata
        .backdrop_path
        .as_ref()
        .filter(|p| !p.trim().is_empty())
        .map(|_| format!("/api/v1/artwork/{id}/backdrop"));

    let media_type = match item.item_type {
        MediaType::Movie => "movie",
        MediaType::Show => "show",
        MediaType::Season => "season",
        MediaType::Episode => "episode",
        MediaType::Anime => "anime",
        MediaType::Music => "music",
        MediaType::HomeVideos => "home_videos",
        MediaType::Audiobook => "audiobook",
        MediaType::LiveChannel => "live_channel",
        MediaType::Unknown => "unknown",
    }
    .to_string();

    let playback_progress = if let Some(p) = playback {
        match p.watch_state {
            WatchState::Completed => Some(1.0),
            WatchState::Unwatched => None,
            WatchState::InProgress => {
                if item.technical.duration_seconds > 0 {
                    Some(
                        (p.playback_position_seconds as f32
                            / item.technical.duration_seconds as f32)
                            .clamp(0.0, 1.0),
                    )
                } else {
                    None
                }
            }
        }
    } else {
        None
    };

    let rating = item.metadata.rating;
    let release_year = item
        .release_year
        .and_then(|y| if y > 0 { Some(y as u32) } else { None });

    // Badge calculation:
    // - If playback has WatchState::InProgress: "RESUME"
    // - Else if item added within last 14 days: "NEW"
    // - Else if resolution contains "4K" or "2160": "4K"
    // - Else: None
    let badge = if let Some(p) = playback {
        if p.watch_state == WatchState::InProgress {
            Some("RESUME".to_string())
        } else {
            calculate_item_badge(item)
        }
    } else {
        calculate_item_badge(item)
    };

    CardViewModel {
        id,
        title,
        subtitle,
        poster_url,
        poster_is_placeholder,
        backdrop_url,
        media_type,
        playback_progress,
        rating,
        release_year,
        badge,
        season: item.metadata.season,
        episode: item.metadata.episode,
        is_favorite,
        duration_seconds: (item.technical.duration_seconds > 0)
            .then_some(item.technical.duration_seconds as u64),
        added_at: (item.added_at > 0).then_some(item.added_at),
    }
}

fn calculate_item_badge(item: &MediaItem) -> Option<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // 14 days in seconds = 14 * 86400 = 1_209_600
    if item.added_at > 0 && now >= item.added_at && (now - item.added_at) <= 14 * 86400 {
        Some("NEW".to_string())
    } else if let Some(res) = &item.technical.resolution {
        let upper = res.to_ascii_uppercase();
        if upper.contains("4K") || upper.contains("2160") {
            Some("4K".to_string())
        } else {
            None
        }
    } else {
        None
    }
}

#[cfg(test)]
mod auto_enrich_card_tests {
    use super::*;
    use kadr_core::models::{MediaItem, MediaType};

    #[test]
    fn card_marks_thumbnail_placeholder_and_appends_poster_rev() {
        let mut thumb_item = MediaItem {
            id: Some(42),
            title: "Inception".to_string(),
            item_type: MediaType::Movie,
            ..Default::default()
        };
        thumb_item.metadata.poster_path = Some("./data/thumbnails/frame42.jpg".to_string());

        let thumb_card = to_card_view_model(&thumb_item, None);
        assert_eq!(
            thumb_card.poster_url.as_deref(),
            Some("/api/v1/artwork/42/poster")
        );
        assert!(thumb_card.poster_is_placeholder);
        let thumb_json = serde_json::to_string(&thumb_card).unwrap();
        assert!(thumb_json.contains("\"poster_is_placeholder\":true"));

        let mut real_item = thumb_item.clone();
        real_item.metadata.poster_path = Some("./data/artwork/item_42_poster.jpg".to_string());
        real_item
            .metadata
            .extra
            .insert("poster_rev".to_string(), serde_json::json!(1764058800_i64));
        let real_card = to_card_view_model(&real_item, None);
        assert_eq!(
            real_card.poster_url.as_deref(),
            Some("/api/v1/artwork/42/poster?v=1764058800")
        );
        assert!(!real_card.poster_is_placeholder);
        let real_json = serde_json::to_string(&real_card).unwrap();
        assert!(!real_json.contains("poster_is_placeholder"));
    }
}
