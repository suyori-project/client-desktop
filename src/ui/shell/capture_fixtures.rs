//! Test-only visual fixtures and procedural artwork for GPUI screenshot verification.
//!
//! Strictly compiled only under `#[cfg(test)]` — never included in release binaries.

#![cfg(test)]
#![forbid(unsafe_code)]

use image::{Rgba, RgbaImage};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::api::v1::{
    AiringScheduleEntry, AuthProviderInfo, CanonicalMedia, CanonicalMediaRelation,
    GetMediaResponse, LibraryEntry, PlaybackPreferences, Profile, RenderedShelf,
    StreamSelectionMode, SyncConflict,
};
use suyori_contracts::suyori::common::v1::{
    AnimeFormat, Artwork, CanonicalRef, EpisodeRef, LocalizedText, MediaDomain, RelationType,
    ReleaseStatus, WatchStatus,
};
use suyori_contracts::suyori::plugin::v1::{EpisodeMetadata, MediaMetadata};
use time::{Duration, OffsetDateTime, UtcOffset};

use super::auth_view::AuthStage;
use super::capture_playback::populate_playback_fixtures;
use super::root_view::RootView;
use crate::ui::image_cache::ImageCache;
use crate::ui::views::library_view::LibraryItem;

type ArtPalette = (&'static str, [u8; 3], [u8; 3], [u8; 3]);

pub(super) fn seed_artwork(cache: &ImageCache) {
    let palettes: &[ArtPalette] = &[
        ("poster-1", [14, 42, 68], [56, 189, 248], [16, 22, 34]),
        ("poster-2", [48, 22, 58], [168, 85, 247], [18, 16, 28]),
        ("poster-3", [20, 48, 42], [52, 211, 153], [14, 24, 22]),
        ("poster-4", [58, 34, 18], [245, 158, 11], [24, 18, 14]),
        ("poster-5", [56, 20, 34], [244, 63, 94], [24, 14, 20]),
        ("poster-6", [24, 34, 64], [99, 102, 241], [15, 18, 30]),
    ];
    for (id, top, mid, bot) in palettes {
        cache.insert_rgba(
            format!("mem://{id}"),
            gradient_art(300, 450, *top, *mid, *bot),
        );
        cache.insert_rgba(
            format!("mem://bg-{id}"),
            gradient_art(1280, 720, *top, *mid, *bot),
        );
        cache.insert_rgba(
            format!("mem://still-{id}"),
            gradient_art(640, 360, *top, *mid, *bot),
        );
    }
}

fn gradient_art(w: u32, h: u32, top: [u8; 3], accent: [u8; 3], bottom: [u8; 3]) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    let cx = (w as f32) * 0.68;
    let cy = (h as f32) * 0.34;
    let rad = (w.max(h) as f32) * 0.55;
    for y in 0..h {
        let ty = (y as f32) / (h.max(1) as f32);
        for x in 0..w {
            let dx = (x as f32) - cx;
            let dy = (y as f32) - cy;
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / rad)
                .clamp(0.0, 1.0)
                .powf(2.2);
            let mut rgb = [0u8; 3];
            for c in 0..3 {
                let base = f32::from(top[c]) * (1.0 - ty) + f32::from(bottom[c]) * ty;
                let v = base * (1.0 - glow * 0.55) + f32::from(accent[c]) * (glow * 0.65);
                rgb[c] = v.clamp(0.0, 255.0) as u8;
            }
            img.put_pixel(x, y, Rgba([rgb[0], rgb[1], rgb[2], 255]));
        }
    }
    img
}

fn localized(text: &str) -> LocalizedText {
    LocalizedText {
        language: "en".to_owned(),
        value: text.to_owned(),
        ..Default::default()
    }
}

fn ts(unix_seconds: i64) -> Timestamp {
    Timestamp {
        seconds: unix_seconds,
        nanos: 0,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_media(
    id: &str,
    domain: MediaDomain,
    title: &str,
    subtitle: &str,
    year: u32,
    eps: Option<u32>,
    score: f32,
    art_key: &str,
    status: Option<(WatchStatus, u32, Option<u32>)>,
) -> CanonicalMedia {
    let cref = CanonicalRef {
        canonical_id: id.to_owned(),
        domain: EnumValue::from(domain),
        ..Default::default()
    };
    let profile_entry = status.map(|(st, prog, user_score)| LibraryEntry {
        media: MessageField::some(cref.clone()),
        status: EnumValue::from(st),
        progress_count: prog,
        score_normalized: user_score,
        notes: "Crisp sound design and pacing.".to_owned(),
        ..Default::default()
    });
    CanonicalMedia {
        r#ref: MessageField::some(cref),
        metadata: MessageField::some(MediaMetadata {
            titles: vec![
                localized(title),
                LocalizedText {
                    language: "ja".to_owned(),
                    value: subtitle.to_owned(),
                    ..Default::default()
                },
            ],
            synopses: vec![localized(
                "An orbital cartographer and a retired salvage pilot follow an unmapped beacon across the outer relay stations, uncovering a signal left decades before the colonies went quiet.",
            )],
            release_year: Some(year),
            total_episodes: eps,
            runtime_seconds: Some(if domain == MediaDomain::Movie {
                7320
            } else {
                1440
            }),
            community_score: Some(score),
            anime_format: if domain == MediaDomain::Anime {
                EnumValue::from(AnimeFormat::Tv)
            } else {
                EnumValue::from(AnimeFormat::Unspecified)
            },
            release_status: EnumValue::from(ReleaseStatus::Releasing),
            genres: vec!["Sci-Fi".into(), "Mystery".into(), "Adventure".into()],
            artwork: vec![
                Artwork {
                    kind: "poster".to_owned(),
                    url: format!("mem://{art_key}"),
                    ..Default::default()
                },
                Artwork {
                    kind: "backdrop".to_owned(),
                    url: format!("mem://bg-{art_key}"),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        profile_entry: profile_entry.map_or_else(MessageField::none, MessageField::some),
        ..Default::default()
    }
}

pub(super) fn populate_demo_state(view: &mut RootView) {
    seed_artwork(&view.image_cache);

    view.auth_stage = AuthStage::SignIn {
        server_host: "media.example.org".to_owned(),
        providers: vec![AuthProviderInfo {
            plugin_id: "oidc-pocketid".to_owned(),
            display_name: "Pocket ID".to_owned(),
            supports_oidc_pkce: true,
            supports_device_flow: true,
            ..Default::default()
        }],
    };
    view.profiles = vec![Profile {
        profile_id: "prof-1".to_owned(),
        name: "Alex".to_owned(),
        is_default: true,
        playback_preferences: MessageField::some(PlaybackPreferences {
            stream_selection_mode: Some(EnumValue::from(StreamSelectionMode::AutoBest)),
            preferred_subtitle_languages: vec!["en".to_owned()],
            preferred_audio_languages: vec!["ja".to_owned()],
            ..Default::default()
        }),
        ..Default::default()
    }];
    view.active_profile_id = Some("prof-1".to_owned());

    let m1 = sample_media(
        "m-1",
        MediaDomain::Anime,
        "Astral Horizon",
        "Hoshizora no Chihei",
        2026,
        Some(24),
        89.0,
        "poster-1",
        Some((WatchStatus::Watching, 5, Some(90))),
    );
    let m2 = sample_media(
        "m-2",
        MediaDomain::Anime,
        "Glass Harbor",
        "Garasu no Minato",
        2025,
        Some(12),
        84.0,
        "poster-2",
        Some((WatchStatus::Watching, 3, Some(85))),
    );
    let m3 = sample_media(
        "m-3",
        MediaDomain::Show,
        "Northern Drift",
        "Season 2",
        2025,
        Some(10),
        87.0,
        "poster-3",
        Some((WatchStatus::Watching, 4, None)),
    );
    let m4 = sample_media(
        "m-4",
        MediaDomain::Movie,
        "Red Meridian",
        "Director's Cut",
        2024,
        None,
        82.0,
        "poster-4",
        Some((WatchStatus::PlanToWatch, 0, None)),
    );
    let m5 = sample_media(
        "m-5",
        MediaDomain::Anime,
        "Solstice Engine",
        "Toji Kikan",
        2026,
        Some(12),
        86.0,
        "poster-5",
        Some((WatchStatus::Completed, 12, Some(92))),
    );
    let m6 = sample_media(
        "m-6",
        MediaDomain::Show,
        "Quiet Orbit",
        "Mini-Series",
        2026,
        Some(8),
        88.0,
        "poster-6",
        Some((WatchStatus::Paused, 2, Some(80))),
    );
    let all_media = vec![
        m1.clone(),
        m2.clone(),
        m3.clone(),
        m4.clone(),
        m5.clone(),
        m6.clone(),
    ];

    view.shelves_by_placement.insert(
        "home",
        vec![
            RenderedShelf {
                shelf_id: "continue-watching".to_owned(),
                title: "Continue Watching".to_owned(),
                items: vec![m1.clone(), m2.clone(), m3.clone(), m6.clone()],
                ..Default::default()
            },
            RenderedShelf {
                shelf_id: "airing-anime".to_owned(),
                title: "Trending Anime".to_owned(),
                items: all_media.clone(),
                ..Default::default()
            },
            RenderedShelf {
                shelf_id: "recent-shows".to_owned(),
                title: "Featured Shows & Films".to_owned(),
                items: vec![m3.clone(), m4.clone(), m6.clone(), m1.clone(), m5.clone()],
                ..Default::default()
            },
        ],
    );

    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let today = OffsetDateTime::now_utc().to_offset(offset);
    let monday = today - Duration::days(i64::from(today.weekday().number_days_from_monday()));
    let mut cal = Vec::new();
    for (day_idx, media) in [
        (0, &m1),
        (1, &m2),
        (2, &m3),
        (2, &m5),
        (3, &m1),
        (4, &m6),
        (5, &m2),
        (6, &m5),
    ] {
        let air = monday + Duration::days(day_idx) + Duration::hours(19 - i64::from(monday.hour()));
        cal.push(AiringScheduleEntry {
            media: MessageField::some(media.clone()),
            episode: MessageField::some(EpisodeMetadata {
                episode_ref: MessageField::some(EpisodeRef {
                    canonical_episode_id: format!("ep-cal-{day_idx}"),
                    episode_number: Some((day_idx as u32) + 4),
                    ..Default::default()
                }),
                titles: vec![localized("Relay Signal")],
                aired_at: MessageField::some(ts(air.unix_timestamp())),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    view.calendar.entries = cal;

    view.library.items = all_media
        .iter()
        .filter_map(|m| {
            m.profile_entry.as_option().map(|e| LibraryItem {
                entry: e.clone(),
                media: m.clone(),
            })
        })
        .collect();
    view.library.conflicts = vec![SyncConflict {
        conflict_id: "conf-1".to_owned(),
        media: m1.r#ref.clone(),
        plugin_id: "tracker_primary".to_owned(),
        plugin_display_name: "Primary Tracker".to_owned(),
        field_name: "progress_count".to_owned(),
        local_value: "6 episodes".to_owned(),
        remote_value: "5 episodes".to_owned(),
        ..Default::default()
    }];

    let episodes: Vec<EpisodeMetadata> = (1..=8)
        .map(|num| EpisodeMetadata {
            episode_ref: MessageField::some(EpisodeRef {
                canonical_episode_id: format!("m1-ep-{num}"),
                episode_number: Some(num),
                ..Default::default()
            }),
            titles: vec![localized(match num {
                1 => "Departure from Relay Seven",
                2 => "Static in the Corridor",
                3 => "Amber Dock",
                4 => "The Long Drift",
                5 => "Calibration Night",
                6 => "Beyond the Beacon",
                7 => "Cold Orbit",
                _ => "Quiet Crossing",
            })],
            synopses: vec![localized(
                "The crew tracks the faint carrier wave past the outer buoy while rationing propellant for the return burn.",
            )],
            aired_at: MessageField::some(ts(
                (today - Duration::days(i64::from(9 - num) * 7)).unix_timestamp(),
            )),
            runtime_seconds: Some(1440),
            still_url: Some(format!("mem://still-poster-{}", ((num - 1) % 6) + 1)),
            is_filler: Some(num == 4),
            ..Default::default()
        })
        .collect();
    view.detail.data = Some(GetMediaResponse {
        media: MessageField::some(m1.clone()),
        episodes,
        relations: vec![
            CanonicalMediaRelation {
                target: m2.r#ref.clone(),
                relation_type: EnumValue::from(RelationType::Sequel),
                titles: vec![localized("Astral Horizon: Second Passage")],
                ..Default::default()
            },
            CanonicalMediaRelation {
                target: m5.r#ref.clone(),
                relation_type: EnumValue::from(RelationType::SideStory),
                titles: vec![localized("Solstice Engine OVA")],
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    view.search_results = all_media.clone();
    view.discover_filters.genre = Some("Sci-Fi".to_owned());
    populate_playback_fixtures(view);
}
