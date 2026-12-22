//! A session-bound offline queue. Never send a previous user's queue to a
//! different endpoint or merge it into the newly selected account.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use suyori_client_core::offline_queue::{OfflineMutation, OfflineProgressQueue};
use suyori_contracts::connectrpc::client::HttpClient;
use suyori_contracts::suyori::api::v1::Profile;
use tempfile::NamedTempFile;
use time::OffsetDateTime;

use crate::DesktopError;
use crate::app::{DesktopAppController, EpisodeProgressInput, PlaybackProgress};

type Controller = DesktopAppController<HttpClient>;

#[derive(Serialize, Deserialize)]
struct Record {
    server: String,
    user: String,
    queue: OfflineProgressQueue,
}

pub(crate) struct Progress {
    server: String,
    path: Option<PathBuf>,
}

impl Progress {
    pub(crate) fn new(server: String, path: Option<PathBuf>) -> Self {
        Self { server, path }
    }

    pub(crate) fn restore(&self, controller: &mut Controller) -> Result<(), DesktopError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if !path.try_exists()? {
            return Ok(());
        }
        let record: Record = serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| DesktopError::InvalidState("invalid offline queue".into()))?;
        if !record.belongs_to(&self.server, controller.profiles()) {
            return Err(DesktopError::InvalidState(
                "offline queue owner mismatch".into(),
            ));
        }
        *controller.offline_queue_mut() = record.queue;
        Ok(())
    }

    pub(crate) fn persist(&self, controller: &Controller) -> Result<(), DesktopError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let user = controller
            .profiles()
            .first()
            .ok_or_else(|| DesktopError::InvalidState("no signed-in profile".into()))?
            .user_id
            .clone();
        let record = Record {
            server: self.server.clone(),
            user,
            queue: controller.offline_queue().clone(),
        };
        record.save(path)
    }

    pub(crate) async fn flush(&self, controller: &mut Controller) -> Result<(), DesktopError> {
        if !controller.offline_queue().is_empty() {
            let report = controller
                .flush_offline_queue(OffsetDateTime::now_utc())
                .await;
            self.persist(controller)?;
            if report.dropped > 0 {
                return Err(DesktopError::InvalidState("progress was rejected".into()));
            }
        }
        Ok(())
    }

    // Persist before attempting token rotation or network I/O. A disconnect
    // during shutdown must leave the last observed position available to replay.
    pub(crate) fn stage(
        &self,
        controller: &mut Controller,
        sample: PlaybackProgress,
    ) -> Result<String, DesktopError> {
        let session = controller.active_playback().ok_or_else(|| {
            DesktopError::InvalidState("progress requires an active session".into())
        })?;
        let input = EpisodeProgressInput {
            canonical_media_id: session.canonical_media_id.clone(),
            canonical_episode_id: session.canonical_episode_id.clone().unwrap_or_default(),
            watched: false,
            position_seconds: Some(sample.position_seconds),
            duration_seconds: Some(sample.duration_seconds),
            paused: sample.paused,
        };
        let key = controller.queue_episode_progress(input, OffsetDateTime::now_utc())?;
        self.persist(controller)?;
        Ok(key)
    }
}

impl Record {
    fn save(&self, path: &Path) -> Result<(), DesktopError> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory)?;
        let mut temp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temp.as_file_mut(), self)
            .map_err(|_| DesktopError::InvalidState("cannot store offline queue".into()))?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    fn belongs_to(&self, server: &str, profiles: &[Profile]) -> bool {
        server == self.server
            && !self.user.is_empty()
            && !profiles.is_empty()
            && profiles.iter().all(|profile| profile.user_id == self.user)
            && self.queue.iter().all(|entry| {
                let id = match &entry.payload {
                    OfflineMutation::EpisodeProgress(item) => &item.profile_id,
                    OfflineMutation::LibraryUpdate(item) => &item.profile_id,
                };
                profiles.iter().any(|p| &p.profile_id == id)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_is_scoped_to_the_original_user_and_server() {
        let record = Record {
            server: "https://alpha.example".into(),
            user: "alice".into(),
            queue: OfflineProgressQueue::new(),
        };
        let profiles = [Profile {
            user_id: "alice".into(),
            ..Default::default()
        }];
        assert!(record.belongs_to("https://alpha.example", &profiles));
        assert!(!record.belongs_to("https://beta.example", &profiles));
        assert!(!record.belongs_to("https://alpha.example", &[]));
        assert!(!record.belongs_to(
            "https://alpha.example",
            &[Profile {
                user_id: "bob".into(),
                ..Default::default()
            }]
        ));
    }

    #[test]
    fn queued_progress_survives_interruption_with_the_original_request_key() {
        use suyori_client_core::offline_queue::{EpisodeProgressMutation, Replay};
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("progress.json");
        let mut record = Record {
            server: "https://alpha.example".into(),
            user: "alice".into(),
            queue: OfflineProgressQueue::new(),
        };
        let key = record
            .queue
            .enqueue_episode_progress(
                EpisodeProgressMutation {
                    profile_id: "home".into(),
                    canonical_media_id: "media".into(),
                    canonical_episode_id: "four".into(),
                    watched: false,
                    position_seconds: Some(9.333),
                    duration_seconds: Some(16.021),
                    paused: true,
                    playback_session_id: Some("session".into()),
                },
                OffsetDateTime::now_utc(),
            )
            .expect("queue sample");
        record.save(&path).expect("stage before network");
        let load = || -> Record {
            serde_json::from_slice(&std::fs::read(&path).expect("read file")).expect("read queue")
        };
        let mut restored = load();
        let profile = |id: &str| Profile {
            user_id: "alice".into(),
            profile_id: id.into(),
            ..Default::default()
        };
        assert!(restored.belongs_to(&record.server, &[profile("home")]));
        assert!(!restored.belongs_to(&record.server, &[profile("guest")]));
        let request = restored
            .queue
            .iter()
            .next()
            .expect("entry")
            .request()
            .expect("replay");
        assert!(
            matches!(request, Replay::Progress(p) if p.idempotency_key == key && p.paused && p.position_seconds == 9.333)
        );
        restored.queue.ack(&key);
        restored.save(&path).expect("persist acknowledgement");
        assert!(load().queue.is_empty());
        assert_eq!(
            std::fs::read_dir(directory.path()).expect("list").count(),
            1
        );
    }
}
