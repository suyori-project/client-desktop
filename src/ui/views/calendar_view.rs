//! Airing Schedule 7-column Week/Month calendar view (`GetAiringSchedule`).
//!
//! Displays circular `#38BDF8` Today badge, softly dimmed past days, `7px` library
//! status dots, tabular episode numbers, and right-aligned local air times.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::AiringScheduleEntry;
use suyori_contracts::suyori::common::v1::MediaDomain;
use time::{Date, Duration, OffsetDateTime, UtcOffset, Weekday};

use crate::ui::components::action_pill::artwork_image;
use crate::ui::format::{episode_code, pick_title, poster_url, proto_to_local, watch_status_color};
use crate::ui::image_cache::ImageCache;
use crate::ui::stability::DeferredLoad;
use crate::ui::theme::{RADIUS_FULL, RADIUS_MD, RADIUS_XS, THEME, tabular_nums};

/// Calendar layout density (`Week` default on desktop/ultrawide, `Month` compact matrix toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum CalendarMode {
    #[default]
    Week,
    Month,
}

/// Interactive Airing Schedule state.
#[derive(Debug, Clone)]
pub(crate) struct CalendarState {
    pub week_offset: i64,
    pub domain: Option<MediaDomain>,
    pub library_only: bool,
    pub mode: CalendarMode,
    pub entries: Vec<AiringScheduleEntry>,
    pub load: DeferredLoad,
    pub error: Option<String>,
}

impl Default for CalendarState {
    fn default() -> Self {
        Self {
            week_offset: 0,
            domain: None,
            library_only: false,
            mode: CalendarMode::Week,
            entries: Vec::new(),
            load: DeferredLoad::default(),
            error: None,
        }
    }
}

/// Number of calendar days displayed for a [`CalendarMode`] (`7` for Week, `28` for Month).
pub(crate) const fn calendar_day_count(mode: CalendarMode) -> i64 {
    match mode {
        CalendarMode::Week => 7,
        CalendarMode::Month => 28,
    }
}

impl CalendarState {
    /// Compute the local Monday–Sunday `[start, end)` UTC window for `self.week_offset`.
    pub(crate) fn window_bounds(&self) -> (Date, Date, OffsetDateTime, OffsetDateTime) {
        let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
        let today = OffsetDateTime::now_utc().to_offset(offset).date();
        let days_from_mon = i64::from(today.weekday().number_days_from_monday());
        let monday = today - Duration::days(days_from_mon) + Duration::weeks(self.week_offset);
        let days = calendar_day_count(self.mode);
        let end_date = monday + Duration::days(days);
        let start_dt = monday
            .midnight()
            .assume_offset(offset)
            .to_offset(UtcOffset::UTC);
        let end_dt = end_date
            .midnight()
            .assume_offset(offset)
            .to_offset(UtcOffset::UTC);
        (monday, end_date - Duration::days(1), start_dt, end_dt)
    }

    /// Human-readable date range (`Dec 21 – Dec 27, 2026`).
    pub(crate) fn range_label(&self) -> String {
        let (start, end, _, _) = self.window_bounds();
        format!(
            "{} {} – {} {}, {}",
            month_abbr(start.month()),
            start.day(),
            month_abbr(end.month()),
            end.day(),
            end.year()
        )
    }
}

/// Render a single clickable airing row inside a day column.
pub(crate) fn calendar_entry_row(
    idx: usize,
    entry: &AiringScheduleEntry,
    compact: bool,
    cache: &ImageCache,
) -> gpui::Stateful<Div> {
    let media = &entry.media;
    let title = pick_title(&media.metadata.titles);
    let ep_code = episode_code(&entry.episode);
    let time_str = entry
        .episode
        .aired_at
        .as_option()
        .and_then(proto_to_local)
        .map(|dt| format!("{:02}:{:02}", dt.hour(), dt.minute()))
        .unwrap_or_else(|| "TBA".to_owned());
    let status_dot = media
        .profile_entry
        .as_option()
        .and_then(|e| e.status.as_known())
        .map(watch_status_color);

    let mut row = div()
        .id(format!("cal-entry-{idx}"))
        .w_full()
        .p(px(8.0))
        .rounded(RADIUS_MD)
        .hover(|s| s.bg(THEME.surface_interactive))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(8.0));

    if !compact {
        let url = poster_url(media);
        row = row.child(
            div()
                .w(px(32.0))
                .h(px(48.0))
                .rounded(RADIUS_XS)
                .overflow_hidden()
                .flex_shrink_0()
                .bg(THEME.artwork_fallback)
                .child(artwork_image(
                    cache,
                    url.as_deref(),
                    media.r#ref.domain.as_known(),
                )),
        );
    }

    let mut title_line = div().w_full().flex().items_center().gap(px(5.0));
    if let Some(dot) = status_dot {
        title_line = title_line.child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded(RADIUS_FULL)
                .bg(dot)
                .flex_shrink_0(),
        );
    }
    title_line = title_line.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(THEME.text_primary)
            .child(title),
    );

    let meta_line = div()
        .w_full()
        .pt(px(2.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .font_features(tabular_nums())
        .text_size(px(12.0))
        .child(div().text_color(THEME.text_secondary).child(ep_code))
        .child(div().text_color(THEME.text_tertiary).child(time_str));

    row.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .child(title_line)
            .child(meta_line),
    )
}

/// Render the full Airing Schedule header and 7-column week/month calendar grid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_calendar_view(
    state: &CalendarState,
    nav_controls: AnyElement,
    filter_controls: AnyElement,
    week_rows: Vec<AnyElement>,
    error_banner: Option<AnyElement>,
    empty_library_cta: Option<AnyElement>,
    is_ultrawide: bool,
) -> Div {
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };

    let mut root = div()
        .w_full()
        .px(px(pad_x))
        .py(px(24.0))
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_size(px(24.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(THEME.text_primary)
                                .child("Airing Schedule"),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_features(tabular_nums())
                                .text_color(THEME.text_secondary)
                                .child(state.range_label()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.0))
                        .child(nav_controls)
                        .child(filter_controls),
                ),
        );

    if let Some(err) = error_banner {
        root = root.child(err);
    }

    if let Some(empty) = empty_library_cta {
        root = root.child(empty);
    } else {
        root = root.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .children(week_rows),
        );
    }

    root
}

/// Build one day column with header (circular `#38BDF8` badge for Today) and airing rows.
pub(crate) fn render_day_column(
    date: Date,
    today: Date,
    is_last: bool,
    compact: bool,
    rows: Vec<AnyElement>,
) -> Div {
    let is_today = date == today;
    let is_past = date < today;
    let day_name = weekday_abbr(date.weekday());

    let day_num = if is_today {
        div()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(RADIUS_FULL)
            .bg(THEME.brand_accent)
            .text_color(THEME.brand_accent_fg)
            .text_size(px(14.0))
            .font_weight(FontWeight::BOLD)
            .font_features(tabular_nums())
            .flex()
            .items_center()
            .justify_center()
            .child(date.day().to_string())
    } else {
        div()
            .h(px(28.0))
            .text_color(if is_past {
                THEME.text_tertiary
            } else {
                THEME.text_primary
            })
            .text_size(px(16.0))
            .font_weight(FontWeight::SEMIBOLD)
            .font_features(tabular_nums())
            .flex()
            .items_center()
            .child(date.day().to_string())
    };

    let mut col = div()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(if compact { 148.0 } else { 480.0 }))
        .px(px(8.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap(px(6.0));
    if !is_last {
        col = col.border_r_1().border_color(THEME.border_subtle);
    }
    if is_past {
        col = col.opacity(0.6);
    }

    col = col.child(
        div()
            .px(px(6.0))
            .pb(px(10.0))
            .mb(px(4.0))
            .border_b_1()
            .border_color(THEME.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_today {
                        THEME.brand_accent
                    } else {
                        THEME.text_tertiary
                    })
                    .child(day_name),
            )
            .child(day_num),
    );

    if rows.is_empty() {
        if compact {
            col
        } else {
            col.child(
                div()
                    .pt(px(28.0))
                    .flex()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(THEME.text_tertiary)
                    .child("Nothing airing"),
            )
        }
    } else {
        col.children(rows)
    }
}

fn weekday_abbr(w: Weekday) -> &'static str {
    match w {
        Weekday::Monday => "MON",
        Weekday::Tuesday => "TUE",
        Weekday::Wednesday => "WED",
        Weekday::Thursday => "THU",
        Weekday::Friday => "FRI",
        Weekday::Saturday => "SAT",
        Weekday::Sunday => "SUN",
    }
}

fn month_abbr(m: time::Month) -> &'static str {
    match m {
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
    }
}
