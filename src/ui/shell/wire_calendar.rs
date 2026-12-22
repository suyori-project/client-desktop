//! `RootView` render wiring for the 7-column Airing Schedule calendar.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use gpui::{AnyElement, Context, div, prelude::*, px};
use suyori_contracts::suyori::common::v1::MediaDomain;
use time::{Date, Duration, OffsetDateTime, UtcOffset};

use super::root_view::RootView;
use crate::ui::components::action_pill::{error_banner, filter_chip, icon_button, secondary_pill};
use crate::ui::format::proto_to_local;
use crate::ui::icons::IconName;
use crate::ui::theme::THEME;
use crate::ui::views::calendar_view::{
    CalendarMode, calendar_entry_row, render_calendar_view, render_day_column,
};

impl RootView {
    pub(super) fn render_calendar_screen(
        &mut self,
        is_ultrawide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let nav_controls = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                icon_button("cal-prev", IconName::ChevronLeft, 32.0, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.calendar.week_offset -= 1;
                        this.load_calendar();
                        cx.notify();
                    },
                )),
            )
            .child(
                filter_chip("cal-today", "Today", self.calendar.week_offset == 0).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.calendar.week_offset = 0;
                        this.load_calendar();
                        cx.notify();
                    }),
                ),
            )
            .child(
                icon_button("cal-next", IconName::ChevronRight, 32.0, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.calendar.week_offset += 1;
                        this.load_calendar();
                        cx.notify();
                    },
                )),
            )
            .into_any_element();

        let filter_controls = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                filter_chip("cal-dom-all", "All", self.calendar.domain.is_none()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.calendar.domain = None;
                        this.load_calendar();
                        cx.notify();
                    }),
                ),
            )
            .child(
                filter_chip(
                    "cal-dom-anime",
                    "Anime",
                    self.calendar.domain == Some(MediaDomain::Anime),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.calendar.domain = Some(MediaDomain::Anime);
                    this.load_calendar();
                    cx.notify();
                })),
            )
            .child(
                filter_chip(
                    "cal-dom-shows",
                    "Shows",
                    self.calendar.domain == Some(MediaDomain::Show),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.calendar.domain = Some(MediaDomain::Show);
                    this.load_calendar();
                    cx.notify();
                })),
            )
            .child(
                filter_chip("cal-my-lib", "My Library", self.calendar.library_only).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.calendar.library_only = !this.calendar.library_only;
                        cx.notify();
                    }),
                ),
            )
            .child(
                filter_chip(
                    "cal-mode-toggle",
                    if self.calendar.mode == CalendarMode::Week {
                        "Week"
                    } else {
                        "Month"
                    },
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.calendar.mode = if this.calendar.mode == CalendarMode::Week {
                        CalendarMode::Month
                    } else {
                        CalendarMode::Week
                    };
                    this.load_calendar();
                    cx.notify();
                })),
            )
            .into_any_element();

        let (start_date, _, _, _) = self.calendar.window_bounds();
        let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
        let today = OffsetDateTime::now_utc().to_offset(offset).date();

        let filtered_entries: Vec<_> = self
            .calendar
            .entries
            .iter()
            .filter(|e| !self.calendar.library_only || e.media.profile_entry.is_set())
            .cloned()
            .collect();

        let empty_lib_cta =
            (self.calendar.library_only && filtered_entries.is_empty()).then(|| {
                div()
                    .w_full()
                    .py(px(80.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .text_color(THEME.text_secondary)
                            .child("None of your library titles air this week."),
                    )
                    .child(
                        secondary_pill("cal-show-all", "Show all airing", None).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.calendar.library_only = false;
                                cx.notify();
                            }),
                        ),
                    )
                    .into_any_element()
            });

        let mut by_day: BTreeMap<Date, Vec<_>> = BTreeMap::new();
        for entry in &filtered_entries {
            if let Some(dt) = entry.episode.aired_at.as_option().and_then(proto_to_local) {
                by_day.entry(dt.date()).or_default().push(entry.clone());
            }
        }

        let compact = self.calendar.mode == CalendarMode::Month;
        let mut day_columns = Vec::new();
        let mut idx = 0usize;
        for day_i in 0..7i64 {
            let date = start_date + Duration::days(day_i);
            let rows: Vec<AnyElement> = by_day
                .get(&date)
                .map(|list| {
                    list.iter()
                        .map(|entry| {
                            idx += 1;
                            let cid = entry.media.r#ref.canonical_id.clone();
                            calendar_entry_row(idx, entry, compact, &self.image_cache)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_title_details(cid.clone(), cx);
                                }))
                                .into_any_element()
                        })
                        .collect()
                })
                .unwrap_or_default();
            day_columns.push(render_day_column(date, today, day_i == 6, rows).into_any_element());
        }

        let err_el = self.calendar.error.clone().map(|msg| {
            let retry = secondary_pill("cal-retry", "Retry", None)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_calendar();
                    cx.notify();
                }))
                .into_any_element();
            error_banner(&msg, "cal-retry", retry).into_any_element()
        });

        render_calendar_view(
            &self.calendar,
            nav_controls,
            filter_controls,
            day_columns,
            err_el,
            empty_lib_cta,
            is_ultrawide,
        )
        .into_any_element()
    }
}
