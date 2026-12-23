//! Test-only stream-option and playback-session fixtures for GPUI screenshot capture.
//!
//! Strictly compiled only under `#[cfg(test)]` — never included in release binaries.

#![cfg(test)]
#![forbid(unsafe_code)]

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::suyori::api::v1::{RankedStreamOption, ResolvePlaybackResponse};
use suyori_contracts::suyori::common::v1::{
    DeliveryMode, DolbyVisionProfile, FallbackDecision, FallbackTrace, HdrProfile,
};
use suyori_contracts::suyori::plugin::v1::{
    AvailabilityState, ChapterMark, MediaSegment, MediaSegmentKind, MediaStreamDescriptor,
};

use super::root_view::RootView;
use crate::app::ActivePlaybackSession;

pub(super) fn populate_playback_fixtures(view: &mut RootView) {
    view.selector.canonical_media_id = "m-1".to_owned();
    view.selector.canonical_episode_id = Some("m1-ep-6".to_owned());
    view.selector.title = "Astral Horizon · Ep 6 — Beyond the Beacon".to_owned();
    view.selector.backdrop_url = Some("mem://bg-poster-1".to_owned());
    view.selector.resume_seconds = Some(862.0);
    view.selector.options = vec![
        RankedStreamOption {
            option_id: "opt-1".to_owned(),
            release_title:
                "[SubsPlease] Astral Horizon - 06 (2160p HEVC 10bit DV HDR10 Dual-Audio ASS).mkv"
                    .to_owned(),
            height: Some(2160),
            availability: EnumValue::from(AvailabilityState::InstantCached),
            source_tier: Some("remux".to_owned()),
            video_codec: Some("hevc".to_owned()),
            bit_depth: Some(10),
            audio_codec: Some("flac".to_owned()),
            audio_channels: Some(6),
            audio_languages: vec!["ja".into(), "en".into()],
            subtitle_languages: vec!["en".into(), "ja".into()],
            hdr_profile: Some(EnumValue::from(HdrProfile::DolbyVision)),
            dolby_vision_profile: Some(EnumValue::from(DolbyVisionProfile::DvHdr10)),
            dual_audio: Some(true),
            badges: vec!["ASS".into()],
            release_group: Some("SubsPlease".into()),
            size_bytes: 3_865_470_566,
            bitrate_kbps: Some(21_400),
            acquisition_allowed: true,
            ..Default::default()
        },
        RankedStreamOption {
            option_id: "opt-2".to_owned(),
            release_title: "[Erai-raws] Astral Horizon - 06 [1080p][HEVC 10bit][ASS].mkv"
                .to_owned(),
            height: Some(1080),
            availability: EnumValue::from(AvailabilityState::OnDemandStreamable),
            source_tier: Some("web-dl".to_owned()),
            video_codec: Some("hevc".to_owned()),
            bit_depth: Some(10),
            audio_codec: Some("aac".to_owned()),
            audio_channels: Some(2),
            audio_languages: vec!["ja".into()],
            subtitle_languages: vec!["en".into()],
            badges: vec!["ASS".into()],
            release_group: Some("Erai-raws".into()),
            size_bytes: 1_503_238_553,
            bitrate_kbps: Some(8_200),
            acquisition_allowed: true,
            ..Default::default()
        },
        RankedStreamOption {
            option_id: "opt-3".to_owned(),
            release_title: "[Archive] Astral Horizon - S01E06 1080p BluRay x265 10bit.mkv"
                .to_owned(),
            height: Some(1080),
            availability: EnumValue::from(AvailabilityState::UncachedDownloadRequired),
            source_tier: Some("bluray".to_owned()),
            video_codec: Some("hevc".to_owned()),
            bit_depth: Some(10),
            audio_codec: Some("opus".to_owned()),
            audio_channels: Some(2),
            audio_languages: vec!["ja".into()],
            subtitle_languages: vec!["en".into()],
            release_group: Some("Archive".into()),
            size_bytes: 2_147_483_648,
            bitrate_kbps: Some(11_500),
            acquisition_allowed: true,
            ..Default::default()
        },
    ];

    view.player_state.series_title = "Astral Horizon".to_owned();
    view.player_state.episode_subtitle = "Ep 6 · Beyond the Beacon".to_owned();
    view.player_state.session = Some(ActivePlaybackSession {
        server_origin: "https://media.example.org".to_owned(),
        playback_session_id: "sess-019d94f2-8c20".to_owned(),
        profile_id: "prof-1".to_owned(),
        canonical_media_id: "m-1".to_owned(),
        canonical_episode_id: Some("m1-ep-6".to_owned()),
        resolved: ResolvePlaybackResponse {
            primary_stream: MessageField::some(MediaStreamDescriptor {
                stream_url: "https://media.example.org/media/streams/demo-ticket".to_owned(),
                ..Default::default()
            }),
            segments: vec![MediaSegment {
                kind: EnumValue::from(MediaSegmentKind::Intro),
                start_seconds: 0.0,
                end_seconds: 4.5,
                ..Default::default()
            }],
            chapters: vec![
                ChapterMark {
                    title: "Opening".to_owned(),
                    start_seconds: 0.0,
                    end_seconds: 4.5,
                    ..Default::default()
                },
                ChapterMark {
                    title: "Part A — Outer Relay".to_owned(),
                    start_seconds: 4.5,
                    end_seconds: 12.0,
                    ..Default::default()
                },
            ],
            trace: MessageField::some(FallbackTrace {
                trace_id: "tr-7f3a91c2".to_owned(),
                selected_mode: EnumValue::from(DeliveryMode::DirectStream),
                selected_source_plugin_id: "plugin-primary".to_owned(),
                decisions: vec![FallbackDecision {
                    step: "direct_play_check".to_owned(),
                    outcome: "selected".to_owned(),
                    reason: "native libmpv supports HEVC Main 10 + ASS".to_owned(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        },
    });
}
