//! Plain-language formatting and metadata extraction helpers.
//!
//! Ensures zero raw protocol enum names, UUIDs, or internal terminology ever leak
//! onto primary viewer surfaces.

#![forbid(unsafe_code)]

use gpui::Rgba;
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::api::v1::CanonicalMedia;
use suyori_contracts::suyori::common::v1::{
    AnimeFormat, DeliveryMode, LocalizedText, MediaDomain, RelationType, ReleaseStatus, WatchStatus,
};
use suyori_contracts::suyori::plugin::v1::EpisodeMetadata;
use time::{Duration, OffsetDateTime, UtcOffset};

pub(crate) use super::format_stream::{
    format_stream_metrics, format_stream_specs, hdr_badge_label,
};

use super::icons::IconName;
use super::theme::THEME;

/// Choose the primary display title from localized candidates (English -> default -> first).
pub(crate) fn pick_title(titles: &[LocalizedText]) -> String {
    titles
        .iter()
        .find(|t| t.language.eq_ignore_ascii_case("en") && !t.value.trim().is_empty())
        .or_else(|| {
            titles
                .iter()
                .find(|t| t.language.is_empty() && !t.value.trim().is_empty())
        })
        .or_else(|| titles.iter().find(|t| !t.value.trim().is_empty()))
        .map(|t| t.value.trim().to_owned())
        .unwrap_or_else(|| "Untitled".to_owned())
}

/// Choose a distinct secondary original/romaji subtitle when different from the display title.
pub(crate) fn pick_subtitle(titles: &[LocalizedText], primary: &str) -> Option<String> {
    titles
        .iter()
        .find(|t| {
            !t.value.trim().is_empty()
                && !t.value.trim().eq_ignore_ascii_case(primary)
                && matches!(
                    t.language.to_ascii_lowercase().as_str(),
                    "ja-latn" | "romaji" | "ja" | "native" | "original"
                )
        })
        .map(|t| t.value.trim().to_owned())
}

/// Choose the best synopsis string from localized candidates.
pub(crate) fn pick_synopsis(synopses: &[LocalizedText]) -> Option<String> {
    synopses
        .iter()
        .find(|t| t.language.eq_ignore_ascii_case("en") && !t.value.trim().is_empty())
        .or_else(|| synopses.iter().find(|t| !t.value.trim().is_empty()))
        .map(|t| t.value.trim().to_owned())
}

/// Extract preferred `2:3` poster URL for a media item.
pub(crate) fn poster_url(media: &CanonicalMedia) -> Option<String> {
    media
        .metadata
        .artwork
        .iter()
        .find(|a| a.kind.eq_ignore_ascii_case("poster") && !a.url.trim().is_empty())
        .or_else(|| {
            media
                .metadata
                .artwork
                .iter()
                .find(|a| a.kind.eq_ignore_ascii_case("cover") && !a.url.trim().is_empty())
        })
        .or_else(|| {
            media
                .metadata
                .artwork
                .iter()
                .find(|a| !a.kind.eq_ignore_ascii_case("backdrop") && !a.url.trim().is_empty())
        })
        .map(|a| a.url.clone())
}

/// Extract preferred landscape `16:9` backdrop URL for a media item.
pub(crate) fn backdrop_url(media: &CanonicalMedia) -> Option<String> {
    media
        .metadata
        .backdrop_url
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            media
                .metadata
                .artwork
                .iter()
                .find(|a| {
                    (a.kind.eq_ignore_ascii_case("backdrop")
                        || a.kind.eq_ignore_ascii_case("banner"))
                        && !a.url.trim().is_empty()
                })
                .map(|a| a.url.clone())
        })
        .or_else(|| poster_url(media))
}

/// Extract preferred `16:9` episode still URL, falling back to series backdrop.
pub(crate) fn episode_still_url(ep: &EpisodeMetadata, media: &CanonicalMedia) -> Option<String> {
    ep.still_url
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            ep.artwork
                .iter()
                .find(|a| !a.url.trim().is_empty())
                .map(|a| a.url.clone())
        })
        .or_else(|| backdrop_url(media))
}

/// Domain icon for shared `ArtworkFallback` (never letter avatars).
pub(crate) fn domain_icon(domain: Option<MediaDomain>) -> IconName {
    match domain {
        Some(MediaDomain::Anime) => IconName::Sparkles,
        Some(MediaDomain::Show) => IconName::Tv,
        Some(MediaDomain::Movie) => IconName::Film,
        _ => IconName::Film,
    }
}

/// Plain-language watch status label.
pub(crate) fn watch_status_label(status: WatchStatus) -> &'static str {
    match status {
        WatchStatus::Watching => "Watching",
        WatchStatus::Rewatching => "Rewatching",
        WatchStatus::Paused => "On Hold",
        WatchStatus::Completed => "Completed",
        WatchStatus::PlanToWatch => "Plan to Watch",
        WatchStatus::Dropped => "Dropped",
        WatchStatus::Unspecified => "In Library",
    }
}

/// Status dot color token from `tokens.json`.
pub(crate) fn watch_status_color(status: WatchStatus) -> Rgba {
    match status {
        WatchStatus::Watching | WatchStatus::Rewatching => THEME.status_watching,
        WatchStatus::Completed => THEME.status_completed,
        WatchStatus::Paused => THEME.status_on_hold,
        WatchStatus::Dropped => THEME.status_dropped,
        WatchStatus::PlanToWatch | WatchStatus::Unspecified => THEME.status_plan_to_watch,
    }
}

/// Short human-readable media format tag (`TV`, `Movie`, `OVA`, `Show`).
pub(crate) fn format_media_kind(media: &CanonicalMedia) -> &'static str {
    match media.r#ref.domain.as_known() {
        Some(MediaDomain::Movie) => "Movie",
        Some(MediaDomain::Show) => "Series",
        Some(MediaDomain::Anime) => match media.metadata.anime_format.as_known() {
            Some(AnimeFormat::Movie) => "Movie",
            Some(AnimeFormat::Ova) => "OVA",
            Some(AnimeFormat::Ona) => "ONA",
            Some(AnimeFormat::Special) => "Special",
            Some(AnimeFormat::Music) => "Music",
            _ => "TV",
        },
        _ => "Title",
    }
}

/// Plain-language release status label.
pub(crate) fn release_status_label(status: ReleaseStatus) -> Option<&'static str> {
    match status {
        ReleaseStatus::Releasing => Some("Airing"),
        ReleaseStatus::Finished => Some("Finished"),
        ReleaseStatus::NotYetReleased => Some("Upcoming"),
        ReleaseStatus::Hiatus => Some("Hiatus"),
        ReleaseStatus::Cancelled => Some("Cancelled"),
        ReleaseStatus::Unspecified => None,
    }
}

/// Plain-language relation label for the Related Seasons rail.
pub(crate) fn relation_label(kind: RelationType) -> &'static str {
    match kind {
        RelationType::Sequel => "SEQUEL",
        RelationType::Prequel => "PREQUEL",
        RelationType::SideStory => "SIDE STORY",
        RelationType::SpinOff => "SPIN-OFF",
        RelationType::Adaptation => "ADAPTATION",
        RelationType::Parent => "PARENT",
        RelationType::Summary => "SUMMARY",
        RelationType::Alternative => "ALTERNATIVE",
        RelationType::Collection => "COLLECTION",
        RelationType::Unspecified => "RELATED",
    }
}

/// Plain-language delivery mode label (used inside Stats for Nerds).
#[allow(deprecated)]
pub(crate) fn delivery_mode_label(mode: DeliveryMode) -> &'static str {
    match mode {
        DeliveryMode::DirectRedirect | DeliveryMode::DirectStream => "Direct Stream",
        DeliveryMode::LosslessRemux => "Lossless Remux",
        DeliveryMode::AudioTranscode => "Audio Transcode",
        DeliveryMode::VideoTranscode => "Video Transcode",
        DeliveryMode::Unspecified => "Auto",
    }
}

/// Plain-language sync conflict field label (never raw proto field names).
pub(crate) fn conflict_field_label(field: &str) -> &str {
    match field {
        "status" => "Watch status",
        "progress_count" | "progress" => "Episodes watched",
        "score_normalized" | "score" => "Score",
        "notes" => "Notes",
        "rewatch_count" => "Rewatches",
        other => other,
    }
}

/// Format an episode code (`S02E04` for multi-season Shows, `Ep 12` for Anime).
pub(crate) fn episode_code(ep: &EpisodeMetadata) -> String {
    let r = &ep.episode_ref;
    match (r.season_number.filter(|&s| s > 0), r.episode_number) {
        (Some(season), Some(num)) => format!("S{season:02}E{num:02}"),
        (Some(season), None) => format!("S{season:02} Special"),
        (None, Some(num)) => format!("Ep {num}"),
        (None, None) => "Special".to_owned(),
    }
}

/// Format playback timestamps (`MM:SS` or `H:MM:SS`) for tabular display.
pub(crate) fn format_timestamp(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "00:00".to_owned();
    }
    let total = seconds.round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Format media duration (`--:--` before duration loads or when non-finite/non-positive).
pub(crate) fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "--:--".to_owned();
    }
    format_timestamp(seconds)
}

/// Format runtime or remaining minutes (`24m`, `1h 48m`).
pub(crate) fn format_minutes(seconds: u32) -> String {
    let mins = seconds / 60;
    if mins >= 60 {
        let h = mins / 60;
        let m = mins % 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    } else {
        format!("{}m", mins.max(1))
    }
}

/// Format local wall-clock `Ends at HH:MM` for remaining playback duration.
pub(crate) fn format_ends_at(remaining_seconds: f64) -> String {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let now = OffsetDateTime::now_utc().to_offset(offset);
    let secs = remaining_seconds.max(0.0).round() as i64;
    let end = now + Duration::seconds(secs);
    format!("Ends at {:02}:{:02}", end.hour(), end.minute())
}

/// Format current local wall-clock time (`HH:MM`).
pub(crate) fn format_local_clock() -> String {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let now = OffsetDateTime::now_utc().to_offset(offset);
    format!("{:02}:{:02}", now.hour(), now.minute())
}

/// Convert a protobuf `Timestamp` into local `OffsetDateTime`.
pub(crate) fn proto_to_local(ts: &Timestamp) -> Option<OffsetDateTime> {
    let utc = OffsetDateTime::from_unix_timestamp(ts.seconds).ok()?;
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    Some(utc.to_offset(offset))
}

/// Format a short local calendar date (`7 Feb 2025`).
pub(crate) fn format_short_date(ts: &Timestamp) -> Option<String> {
    let dt = proto_to_local(ts)?;
    let month = match dt.month() {
        time::Month::January => "Jan",
        time::Month::February => "Feb",
        time::Month::March => "Mar",
        time::Month::April => "Apr",
        time::Month::May => "May",
        time::Month::June => "Jun",
        time::Month::July => "Jul",
        time::Month::August => "Aug",
        time::Month::September => "Sep",
        time::Month::October => "Oct",
        time::Month::November => "Nov",
        time::Month::December => "Dec",
    };
    Some(format!("{} {} {}", dt.day(), month, dt.year()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::format_stream::format_bytes;

    #[test]
    fn formats_timestamps_and_sizes() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(1107.0), "18:27");
        assert_eq!(format_timestamp(5711.0), "1:35:11");
        assert_eq!(format_bytes(1_503_238_553), "1.4 GB");
        assert_eq!(format_bytes(450 * 1024 * 1024), "450 MB");
    }

    #[test]
    fn maps_watch_status_without_raw_enums() {
        assert_eq!(watch_status_label(WatchStatus::Paused), "On Hold");
        assert_eq!(
            watch_status_label(WatchStatus::PlanToWatch),
            "Plan to Watch"
        );
        assert_eq!(conflict_field_label("score_normalized"), "Score");
    }
}
