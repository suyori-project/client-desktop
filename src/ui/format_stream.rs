//! Stream-version formatting helpers: byte sizes, bitrate metrics, codec specs,
//! and concise HDR / Dolby Vision badge labels.

#![forbid(unsafe_code)]

use suyori_contracts::suyori::api::v1::RankedStreamOption;
use suyori_contracts::suyori::common::v1::{DolbyVisionProfile, HdrProfile};

/// Format byte sizes cleanly (`1.4 GB`, `680 MB`).
pub(crate) fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes == 0 {
        return String::new();
    }
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else {
        format!("{:.0} MB", (bytes as f64 / MIB).max(1.0))
    }
}

/// Format stream metrics line (`1.4 GB / ep · 8.1 Mbps` or `28.2 GB · 22.5 Mbps`).
pub(crate) fn format_stream_metrics(opt: &RankedStreamOption) -> String {
    let mut parts = Vec::new();
    if opt.is_season_pack == Some(true)
        && let Some(per_ep) = opt.per_episode_size_bytes.filter(|&b| b > 0)
    {
        parts.push(format!("{} / ep", format_bytes(per_ep)));
    } else if opt.size_bytes > 0 {
        parts.push(format_bytes(opt.size_bytes));
    }
    if let Some(kbps) = opt.bitrate_kbps.filter(|&b| b > 0) {
        parts.push(format!("{:.1} Mbps", f64::from(kbps) / 1000.0));
    }
    parts.join(" · ")
}

/// Build the human-readable technical spec line for a `StreamRow`.
pub(crate) fn format_stream_specs(opt: &RankedStreamOption) -> String {
    let mut parts = Vec::new();
    if let Some(tier) = opt.source_tier.as_deref().filter(|s| !s.is_empty()) {
        parts.push(match tier.to_ascii_lowercase().as_str() {
            // `StreamRow` already surfaces a dedicated `REMUX` badge pill above the spec line.
            "remux" | "bluray" | "bdrip" => "Blu-ray".to_owned(),
            "web-dl" | "webdl" => "WEB-DL".to_owned(),
            "webrip" => "WEBRip".to_owned(),
            _ => tier.to_uppercase(),
        });
    }
    if let Some(vc) = opt.video_codec.as_deref().filter(|s| !s.is_empty()) {
        let mut s = vc.to_uppercase();
        if let Some(bits) = opt.bit_depth.filter(|&b| b >= 8) {
            s.push_str(&format!(" {bits}-bit"));
        }
        parts.push(s);
    }
    if let Some(ac) = opt.audio_codec.as_deref().filter(|s| !s.is_empty()) {
        let mut s = ac.to_uppercase();
        if let Some(ch) = opt.audio_channels {
            let layout = match ch {
                8 => " 7.1",
                6 => " 5.1",
                2 => " 2.0",
                _ => "",
            };
            s.push_str(layout);
        }
        parts.push(s);
    }
    if !opt.audio_languages.is_empty() {
        let langs: Vec<String> = opt
            .audio_languages
            .iter()
            .take(3)
            .map(|l| l.to_uppercase())
            .collect();
        parts.push(format!("{} audio", langs.join(", ")));
    }
    if !opt.subtitle_languages.is_empty() {
        let subs: Vec<String> = opt
            .subtitle_languages
            .iter()
            .take(3)
            .map(|l| l.to_uppercase())
            .collect();
        parts.push(format!("{} subs", subs.join(", ")));
    }
    parts.join(" · ")
}

/// Format concise HDR / Dolby Vision badge text.
pub(crate) fn hdr_badge_label(
    hdr: Option<HdrProfile>,
    dv: Option<DolbyVisionProfile>,
) -> Option<&'static str> {
    match hdr {
        Some(HdrProfile::DolbyVision) => Some(match dv {
            Some(DolbyVisionProfile::DvHdr10) => "DV P8.1",
            Some(DolbyVisionProfile::DvOnly) => "DV P5",
            _ => "DV",
        }),
        Some(HdrProfile::Hdr10Plus) => Some("HDR10+"),
        Some(HdrProfile::Hdr10) => Some("HDR10"),
        Some(HdrProfile::Hlg) => Some("HLG"),
        _ => None,
    }
}
