//! Background API worker reply draining and `RootView` state reconciliation.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use gpui::Context;

use super::auth_view::AuthStage;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::app::PlaybackResolution;
use crate::ui::views::library_view::LibraryItem;
use crate::ui::worker::{WorkerReply, WorkerRequest};

impl RootView {
    pub(crate) fn drain_worker_replies(&mut self, cx: &mut Context<Self>) {
        let mut replies = Vec::new();
        if let Some(worker) = &self.worker {
            while let Ok(reply) = worker.rx.try_recv() {
                replies.push(reply);
            }
        }
        for reply in replies {
            self.apply_reply(reply, cx);
        }
    }

    pub(crate) fn apply_reply(&mut self, reply: WorkerReply, cx: &mut Context<Self>) {
        match reply {
            WorkerReply::Providers(providers) => {
                self.auth_busy = false;
                self.blur_all_fields();
                let host = url::Url::parse(&self.settings.server_url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| self.settings.server_url.clone());
                self.auth_stage = AuthStage::SignIn {
                    server_host: host,
                    providers,
                };
            }
            WorkerReply::AuthorizeBrowser(url) => {
                self.auth_busy = false;
                self.blur_all_fields();
                let _ = open::that_detached(url.as_str());
                let host = url::Url::parse(&self.settings.server_url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default();
                self.auth_stage = AuthStage::AwaitingBrowser {
                    server_host: host,
                    auth_url: url,
                };
            }
            WorkerReply::DeviceCode(device) => {
                self.auth_busy = false;
                self.blur_all_fields();
                let (host, plugin_id) = match &self.auth_stage {
                    AuthStage::SignIn {
                        server_host,
                        providers,
                    } => (
                        server_host.clone(),
                        providers
                            .iter()
                            .find(|p| p.supports_device_flow)
                            .map(|p| p.plugin_id.clone())
                            .unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                };
                let interval = u64::from(device.poll_interval_seconds.max(3));
                let code = device.device_code.clone();
                let pid = plugin_id.clone();
                self.auth_stage = AuthStage::DeviceCode {
                    server_host: host,
                    plugin_id,
                    device,
                };
                self.schedule_device_poll(pid, code, interval, cx);
            }
            WorkerReply::DevicePending => {
                if let AuthStage::DeviceCode {
                    plugin_id, device, ..
                } = &self.auth_stage
                {
                    let interval = u64::from(device.poll_interval_seconds.max(3));
                    self.schedule_device_poll(
                        plugin_id.clone(),
                        device.device_code.clone(),
                        interval,
                        cx,
                    );
                }
            }
            WorkerReply::Authenticated {
                profiles,
                trackers,
                active_profile_id,
            } => {
                self.auth_busy = false;
                self.auth_error = None;
                self.blur_all_fields();
                self.profiles = profiles.clone();
                self.available_trackers = trackers;
                self.active_profile_id = active_profile_id;
                if profiles.len() == 1 {
                    // Auto-skip profile picker for single-profile accounts!
                    let id = profiles[0].profile_id.clone();
                    self.active_profile_id = Some(id.clone());
                    self.sync_playback_preferences_from_profile();
                    self.route = Route::Browse(NavDestination::Home);
                    let seq = self.shelves_load.begin(Instant::now());
                    self.schedule_skeleton_reveal(cx);
                    self.send(WorkerRequest::SelectProfile {
                        profile_id: id,
                        seq,
                    });
                } else {
                    self.sync_playback_preferences_from_profile();
                    self.auth_stage = AuthStage::ProfilePicker { profiles };
                }
            }
            WorkerReply::Shelves {
                profile_id,
                placement,
                shelves,
                seq,
            } => {
                if !profile_id.is_empty() {
                    self.profile_caches
                        .for_profile_mut(&profile_id)
                        .shelves
                        .insert(placement, shelves.clone());
                }
                let same_profile = profile_id.is_empty()
                    || self.active_profile_id.as_deref() == Some(profile_id.as_str());
                if same_profile {
                    if self.shelves_load.finish(seq) {
                        self.shelves_error = None;
                    }
                    self.shelves_by_placement.insert(placement, shelves);
                    if self.route == Route::Auth {
                        self.blur_all_fields();
                        self.route = Route::Browse(NavDestination::Home);
                    }
                }
            }
            WorkerReply::SearchResults { resp, seq } => {
                if self.search_load.finish(seq) {
                    self.search_error = None;
                    self.search_results = resp.items;
                }
            }
            WorkerReply::MediaDetails {
                profile_id,
                media_id,
                details,
                seq,
            } => {
                let details = *details;
                if !profile_id.is_empty() {
                    self.profile_caches
                        .for_profile_mut(&profile_id)
                        .put_detail(media_id.clone(), details.clone());
                }
                let same_profile = profile_id.is_empty()
                    || self.active_profile_id.as_deref() == Some(profile_id.as_str());
                let same_media = self.detail.active_media_id.as_deref() == Some(media_id.as_str());
                if same_profile && same_media && self.detail.load.finish(seq) {
                    self.detail.error = None;
                    if let Some(entry) = details.media.profile_entry.as_option() {
                        self.detail.draft_score = entry.score_normalized.unwrap_or(80);
                        self.detail.draft_progress = entry.progress_count;
                        self.detail.draft_rewatch = entry.rewatch_count;
                        self.notes_field.value = entry.notes.clone();
                    } else {
                        self.notes_field.value.clear();
                    }
                    self.detail.data = Some(details);
                }
            }
            WorkerReply::AiringSchedule {
                profile_id,
                cache_key,
                resp,
                seq,
            } => {
                if !profile_id.is_empty() {
                    self.profile_caches
                        .for_profile_mut(&profile_id)
                        .calendar
                        .insert(cache_key, resp.entries.clone());
                }
                let same_profile = profile_id.is_empty()
                    || self.active_profile_id.as_deref() == Some(profile_id.as_str());
                let cur_key = (
                    self.calendar.week_offset,
                    self.calendar.domain,
                    self.calendar.mode,
                );
                if same_profile && cur_key == cache_key && self.calendar.load.finish(seq) {
                    self.calendar.error = None;
                    self.calendar.entries = resp.entries;
                }
            }
            WorkerReply::LibraryEntries {
                profile_id,
                resp,
                seq,
            } => {
                let items: Vec<LibraryItem> = resp
                    .entries
                    .into_iter()
                    .zip(resp.media)
                    .map(|(entry, media)| LibraryItem { entry, media })
                    .collect();
                if !profile_id.is_empty() {
                    self.profile_caches
                        .for_profile_mut(&profile_id)
                        .library_items = Some(items.clone());
                }
                let same_profile = profile_id.is_empty()
                    || self.active_profile_id.as_deref() == Some(profile_id.as_str());
                if same_profile && self.library.load.finish(seq) {
                    self.library.error = None;
                    self.library.items = items;
                }
            }
            WorkerReply::LibraryUpdated(entry) => {
                let entry = *entry;
                if let Some(pid) = self.active_profile_id.clone() {
                    self.profile_caches
                        .for_profile_mut(&pid)
                        .sync_library_entry(&entry);
                }
                self.library.upsert_entry(entry.clone());
                if let Some(d) = &mut self.detail.data
                    && entry
                        .media
                        .as_option()
                        .is_some_and(|r| r.canonical_id == d.media.r#ref.canonical_id)
                    && let Some(m) = d.media.as_option_mut()
                {
                    m.profile_entry = suyori_contracts::buffa::MessageField::some(entry.clone());
                }
                // Keep Home/domain shelf badges live-synced without manual reload.
                if let Some(cid) = entry.media.as_option().map(|r| r.canonical_id.as_str()) {
                    for shelves in self.shelves_by_placement.values_mut() {
                        for shelf in shelves.iter_mut() {
                            for item in &mut shelf.items {
                                if item.r#ref.canonical_id == cid {
                                    item.profile_entry =
                                        suyori_contracts::buffa::MessageField::some(entry.clone());
                                }
                            }
                        }
                    }
                }
                self.show_toast("Library updated", false);
            }
            WorkerReply::LibraryDeleted(media_id) => {
                if let Some(pid) = self.active_profile_id.clone() {
                    self.profile_caches
                        .for_profile_mut(&pid)
                        .remove_library_entry(&media_id);
                }
                self.library.remove_entry(&media_id);
                if let Some(d) = &mut self.detail.data
                    && d.media.r#ref.canonical_id == media_id
                    && let Some(m) = d.media.as_option_mut()
                {
                    m.profile_entry = suyori_contracts::buffa::MessageField::none();
                }
                for shelves in self.shelves_by_placement.values_mut() {
                    for shelf in shelves.iter_mut() {
                        for item in &mut shelf.items {
                            if item.r#ref.canonical_id == media_id {
                                item.profile_entry = suyori_contracts::buffa::MessageField::none();
                            }
                        }
                    }
                }
                self.show_toast("Removed from library", false);
            }
            WorkerReply::Conflicts {
                profile_id,
                conflicts,
            } => {
                if !profile_id.is_empty() {
                    self.profile_caches.for_profile_mut(&profile_id).conflicts =
                        Some(conflicts.clone());
                }
                let same_profile = profile_id.is_empty()
                    || self.active_profile_id.as_deref() == Some(profile_id.as_str());
                if same_profile {
                    self.library.conflicts = conflicts;
                    if self.library.conflicts.is_empty() {
                        self.library.conflicts_drawer_open = false;
                    }
                }
            }
            WorkerReply::SyncCompleted(summary) => {
                self.library.syncing = false;
                let total = summary.imported_entries + summary.updated_entries;
                self.show_toast(format!("Library synced · {total} updated"), false);
                self.load_library(cx);
            }
            WorkerReply::PlaybackOptions {
                media_id,
                episode_id,
                response,
                seq,
            } => {
                if self.selector.canonical_media_id == media_id
                    && self.selector.canonical_episode_id == episode_id
                    && self.selector.load.finish(seq)
                {
                    self.selector.error = None;
                    self.selector.options = response.options;
                }
            }
            WorkerReply::PlaybackResolved {
                resolution,
                start_seconds,
                continuation,
                font_dir,
                is_failover,
            } => match resolution {
                PlaybackResolution::Ready(session) => {
                    self.start_video_session(
                        *session,
                        start_seconds,
                        continuation,
                        font_dir,
                        is_failover,
                        cx,
                    );
                }
                PlaybackResolution::Acquiring { progress, .. } => {
                    let delay = u64::from(progress.retry_after_seconds.max(2));
                    self.selector.cache_progress = Some(progress);
                    let media_id = self.selector.canonical_media_id.clone();
                    let episode_id = self.selector.canonical_episode_id.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_secs(delay))
                            .await;
                        let _ = this.update(cx, |view, _| {
                            if view.selector.acquiring_option_id.is_some() {
                                view.send(WorkerRequest::PollCache {
                                    media_id,
                                    episode_id,
                                    start_seconds,
                                });
                            }
                        });
                    })
                    .detach();
                }
                PlaybackResolution::Failed => {
                    self.selector.acquiring_option_id = None;
                    self.selector.cache_progress = None;
                    self.show_toast("Couldn't prepare this stream. Pick another version.", true);
                }
            },
            WorkerReply::ProfilesUpdated { profiles, trackers } => {
                self.profiles = profiles;
                self.available_trackers = trackers;
                self.sync_playback_preferences_from_profile();
            }
            WorkerReply::RoomUpdated(room) => {
                self.player_state.active_room = room;
            }
            WorkerReply::QueueCount(count) => {
                self.pending_queue_count = count;
            }
            WorkerReply::Toast(msg) => self.show_toast(msg, false),
            WorkerReply::Error {
                context,
                message,
                seq,
            } => match context {
                "connect" | "auth" => {
                    self.auth_busy = false;
                    self.auth_error = Some(message);
                }
                "shelves" => {
                    if self.shelves_load.finish(seq) {
                        self.shelves_error = Some(message);
                    }
                }
                "search" => {
                    if self.search_load.finish(seq) {
                        self.search_error = Some(message);
                    }
                }
                "details" => {
                    if self.detail.load.finish(seq) {
                        self.detail.error = Some(message);
                    }
                }
                "calendar" => {
                    if self.calendar.load.finish(seq) {
                        self.calendar.error = Some(message);
                    }
                }
                "library" => {
                    if self.library.load.finish(seq) {
                        self.library.error = Some(message);
                    }
                }
                "options" => {
                    if self.selector.load.finish(seq) {
                        self.selector.error = Some(message);
                    }
                }
                "playback" => {
                    self.selector.acquiring_option_id = None;
                    self.selector.cache_progress = None;
                    if self.route == Route::Player {
                        let _ = self.video_player.borrow_mut().stop();
                        self.player_state.recovery_error = Some(message);
                    } else {
                        self.show_toast(message, true);
                    }
                }
                _ => self.show_toast(message, true),
            },
        }
    }

    pub(super) fn schedule_device_poll(
        &self,
        plugin_id: String,
        device_code: String,
        delay_secs: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(delay_secs))
                .await;
            let _ = this.update(cx, |view, _| {
                if matches!(view.auth_stage, AuthStage::DeviceCode { .. }) {
                    view.send(WorkerRequest::PollDeviceLogin {
                        plugin_id,
                        device_code,
                    });
                }
            });
        })
        .detach();
    }
}
