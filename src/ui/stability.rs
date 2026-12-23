//! Visual stability primitives: `<150ms` skeleton flash suppression, out-of-order
//! response sequencing, per-profile in-memory view/detail caching with scroll
//! restoration, and OS reduced-motion aware `150–250ms` transitions.

#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{Pixels, Point};
use suyori_contracts::suyori::api::v1::{
    AiringScheduleEntry, GetMediaResponse, LibraryEntry, RenderedShelf, SyncConflict,
};
use suyori_contracts::suyori::common::v1::MediaDomain;

use crate::ui::shell::nav_rail::NavDestination;
use crate::ui::views::calendar_view::CalendarMode;
use crate::ui::views::library_view::LibraryItem;

/// Delay before displaying cold loading skeletons so fast (`< 150ms`) requests never flash.
pub(crate) const SKELETON_SUPPRESS_DELAY: Duration = Duration::from_millis(150);
/// Smooth artwork fade-in duration (`150–250ms` motion budget).
pub(crate) const ARTWORK_FADE_DURATION: Duration = Duration::from_millis(180);
/// Smooth hero spotlight crossfade duration (`150–250ms` motion budget).
pub(crate) const HERO_CROSSFADE_DURATION: Duration = Duration::from_millis(200);
/// Smooth modal/sheet reveal duration (`150–250ms` motion budget).
pub(crate) const MODAL_FADE_DURATION: Duration = Duration::from_millis(180);

const MAX_CACHED_DETAILS_PER_PROFILE: usize = 64;

/// Route key identifying a scrollable main viewport for instant scroll restoration.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ScrollRouteKey {
    Browse(NavDestination),
    TitleDetails(String),
}

/// Detect whether OS or user environment requests reduced motion.
///
/// Evaluated once per process so render passes incur zero syscalls.
pub(crate) fn prefers_reduced_motion() -> bool {
    static REDUCED: OnceLock<bool> = OnceLock::new();
    *REDUCED.get_or_init(detect_reduced_motion)
}

fn detect_reduced_motion() -> bool {
    if let Ok(val) = std::env::var("SUYORI_REDUCED_MOTION")
        && matches!(val.trim(), "1" | "true" | "TRUE" | "yes" | "YES")
    {
        return true;
    }
    if let Ok(val) = std::env::var("GTK_ENABLE_ANIMATIONS")
        && matches!(val.trim(), "0" | "false" | "FALSE" | "no" | "NO")
    {
        return true;
    }
    if let Ok(val) = std::env::var("REDUCED_MOTION")
        && matches!(val.trim(), "1" | "true" | "TRUE")
    {
        return true;
    }
    false
}

/// Compute eased opacity `[0.0, 1.0]` and whether animation frames should continue.
///
/// Immediately returns `(1.0, false)` when `reduced_motion` is enabled or `started_at` is `None`.
pub(crate) fn transition_opacity(
    started_at: Option<Instant>,
    duration: Duration,
    now: Instant,
    reduced_motion: bool,
) -> (f32, bool) {
    if reduced_motion || duration.is_zero() {
        return (1.0, false);
    }
    let Some(start) = started_at else {
        return (1.0, false);
    };
    let elapsed = now.saturating_duration_since(start);
    if elapsed >= duration {
        return (1.0, false);
    }
    let t = (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
    // Smooth ease-out cubic: quick visual response with calm settle.
    let inv = 1.0 - t;
    let eased = 1.0 - inv * inv * inv;
    (eased.clamp(0.0, 1.0), true)
}

/// Tracks an in-flight asynchronous load with monotonic request sequencing
/// (rejecting out-of-order stale replies) and `< 150ms` skeleton flash suppression.
#[derive(Debug, Clone, Default)]
pub(crate) struct DeferredLoad {
    seq: u64,
    in_flight_since: Option<Instant>,
}

impl DeferredLoad {
    /// Start a new in-flight request at `now`, returning its unique sequence token.
    pub(crate) fn begin(&mut self, now: Instant) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.in_flight_since = Some(now);
        self.seq
    }

    /// Complete request `seq`. Returns `true` if `seq` is the latest active request
    /// (or `0` for unsolicited/cached sync), clearing in-flight state.
    pub(crate) fn finish(&mut self, seq: u64) -> bool {
        if seq != 0 && seq != self.seq {
            return false;
        }
        self.in_flight_since = None;
        true
    }

    /// Cancel any active loading indicator and invalidate older in-flight replies.
    pub(crate) fn cancel(&mut self) {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.in_flight_since = None;
    }

    /// True if a request is currently in flight.
    pub(crate) fn is_in_flight(&self) -> bool {
        self.in_flight_since.is_some()
    }

    /// True ONLY when no live content exists AND the load has exceeded `150ms`.
    pub(crate) fn should_show_skeleton(&self, has_live_content: bool, now: Instant) -> bool {
        if has_live_content {
            return false;
        }
        self.in_flight_since.is_some_and(|started| {
            now.saturating_duration_since(started) >= SKELETON_SUPPRESS_DELAY
        })
    }

    /// Current sequence number.
    #[cfg(test)]
    pub(crate) fn current_seq(&self) -> u64 {
        self.seq
    }
}

/// Cache key for a calendar window query.
pub(crate) type CalendarCacheKey = (i64, Option<MediaDomain>, CalendarMode);

/// Per-profile in-memory cache enabling `< 50ms` back-navigation, tab preservation,
/// stale-while-revalidate background refresh, and scroll offset restoration.
#[derive(Default)]
pub(crate) struct ProfileViewCache {
    pub shelves: HashMap<&'static str, Vec<RenderedShelf>>,
    details: HashMap<String, GetMediaResponse>,
    detail_order: VecDeque<String>,
    pub library_items: Option<Vec<LibraryItem>>,
    pub conflicts: Option<Vec<SyncConflict>>,
    pub calendar: HashMap<CalendarCacheKey, Vec<AiringScheduleEntry>>,
    pub scroll_offsets: HashMap<ScrollRouteKey, Point<Pixels>>,
}

impl ProfileViewCache {
    /// Look up cached Title Details for `media_id`.
    pub(crate) fn get_detail(&self, media_id: &str) -> Option<&GetMediaResponse> {
        self.details.get(media_id)
    }

    /// Store or refresh Title Details for `media_id` inside bounded LRU capacity.
    pub(crate) fn put_detail(&mut self, media_id: String, response: GetMediaResponse) {
        if !self.details.contains_key(&media_id) {
            while self.detail_order.len() >= MAX_CACHED_DETAILS_PER_PROFILE {
                if let Some(oldest) = self.detail_order.pop_front() {
                    self.details.remove(&oldest);
                }
            }
            self.detail_order.push_back(media_id.clone());
        }
        self.details.insert(media_id, response);
    }

    /// Save scroll offset for `route`.
    pub(crate) fn save_scroll(&mut self, route: ScrollRouteKey, offset: Point<Pixels>) {
        self.scroll_offsets.insert(route, offset);
    }

    /// Read saved scroll offset for `route`, if any.
    pub(crate) fn saved_scroll(&self, route: &ScrollRouteKey) -> Option<Point<Pixels>> {
        self.scroll_offsets.get(route).copied()
    }

    /// Propagate a `LibraryEntry` update across cached shelves, details, and library list.
    pub(crate) fn sync_library_entry(&mut self, entry: &LibraryEntry) {
        let Some(cid) = entry.media.as_option().map(|r| r.canonical_id.as_str()) else {
            return;
        };
        if let Some(detail) = self.details.get_mut(cid)
            && let Some(m) = detail.media.as_option_mut()
        {
            m.profile_entry = suyori_contracts::buffa::MessageField::some(entry.clone());
        }
        for shelves in self.shelves.values_mut() {
            for shelf in shelves.iter_mut() {
                for item in &mut shelf.items {
                    if item.r#ref.canonical_id == cid {
                        item.profile_entry =
                            suyori_contracts::buffa::MessageField::some(entry.clone());
                    }
                }
            }
        }
        if let Some(items) = &mut self.library_items
            && let Some(slot) = items
                .iter_mut()
                .find(|it| it.media.r#ref.canonical_id == cid)
        {
            slot.entry = entry.clone();
            slot.media.profile_entry = suyori_contracts::buffa::MessageField::some(entry.clone());
        }
    }

    /// Propagate a deleted library entry across cached shelves, details, and library list.
    pub(crate) fn remove_library_entry(&mut self, media_id: &str) {
        if let Some(detail) = self.details.get_mut(media_id)
            && let Some(m) = detail.media.as_option_mut()
        {
            m.profile_entry = suyori_contracts::buffa::MessageField::none();
        }
        for shelves in self.shelves.values_mut() {
            for shelf in shelves.iter_mut() {
                for item in &mut shelf.items {
                    if item.r#ref.canonical_id == media_id {
                        item.profile_entry = suyori_contracts::buffa::MessageField::none();
                    }
                }
            }
        }
        if let Some(items) = &mut self.library_items {
            items.retain(|it| it.media.r#ref.canonical_id != media_id);
        }
    }
}

/// Strictly isolated per-profile cache store.
#[derive(Default)]
pub(crate) struct ProfileCacheStore {
    by_profile: HashMap<String, ProfileViewCache>,
}

impl ProfileCacheStore {
    /// Borrow the cache for `profile_id`, creating it if missing.
    pub(crate) fn for_profile_mut(&mut self, profile_id: &str) -> &mut ProfileViewCache {
        self.by_profile.entry(profile_id.to_owned()).or_default()
    }

    /// Read-only access to `profile_id`'s cache.
    pub(crate) fn for_profile(&self, profile_id: &str) -> Option<&ProfileViewCache> {
        self.by_profile.get(profile_id)
    }

    /// Drop all cached views on sign-out or server switch.
    pub(crate) fn clear(&mut self) {
        self.by_profile.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn suppresses_skeletons_below_150ms_and_during_background_refresh() {
        let mut load = DeferredLoad::default();
        let t0 = Instant::now();
        let seq = load.begin(t0);

        // Fast request (< 150ms): no skeleton flash.
        assert!(!load.should_show_skeleton(false, t0 + Duration::from_millis(40)));
        assert!(!load.should_show_skeleton(false, t0 + Duration::from_millis(149)));
        // Slow cold load (>= 150ms) with no live content: show exact-geometry skeleton.
        assert!(load.should_show_skeleton(false, t0 + Duration::from_millis(150)));
        // Background refresh with live content visible: NEVER replace live UI with skeleton.
        assert!(!load.should_show_skeleton(true, t0 + Duration::from_millis(500)));

        assert!(load.finish(seq));
        assert!(!load.should_show_skeleton(false, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn rejects_out_of_order_stale_responses() {
        let mut load = DeferredLoad::default();
        let t0 = Instant::now();
        let seq_a = load.begin(t0);
        let seq_b = load.begin(t0 + Duration::from_millis(20));

        // Newer B completes first.
        assert!(load.finish(seq_b));
        assert!(!load.is_in_flight());
        // Delayed older A arrives later and is rejected.
        assert!(!load.finish(seq_a));
        assert_eq!(load.current_seq(), seq_b);
    }

    #[test]
    fn transition_opacity_respects_reduced_motion_and_ramps_smoothly() {
        let t0 = Instant::now();
        assert_eq!(
            transition_opacity(Some(t0), ARTWORK_FADE_DURATION, t0, true),
            (1.0, false)
        );
        let (mid_alpha, animating) = transition_opacity(
            Some(t0),
            ARTWORK_FADE_DURATION,
            t0 + Duration::from_millis(90),
            false,
        );
        assert!(animating);
        assert!(mid_alpha > 0.5 && mid_alpha < 1.0);
        assert_eq!(
            transition_opacity(
                Some(t0),
                ARTWORK_FADE_DURATION,
                t0 + ARTWORK_FADE_DURATION,
                false
            ),
            (1.0, false)
        );
    }

    #[test]
    fn profile_cache_isolates_profiles_and_restores_scroll_positions() {
        let mut store = ProfileCacheStore::default();
        let home_key = ScrollRouteKey::Browse(NavDestination::Home);
        store
            .for_profile_mut("prof-a")
            .save_scroll(home_key.clone(), Point::new(px(0.0), px(-420.0)));
        store
            .for_profile_mut("prof-b")
            .save_scroll(home_key.clone(), Point::new(px(0.0), px(-120.0)));

        assert_eq!(
            store
                .for_profile("prof-a")
                .and_then(|c| c.saved_scroll(&home_key)),
            Some(Point::new(px(0.0), px(-420.0)))
        );
        assert_eq!(
            store
                .for_profile("prof-b")
                .and_then(|c| c.saved_scroll(&home_key)),
            Some(Point::new(px(0.0), px(-120.0)))
        );
    }
}
