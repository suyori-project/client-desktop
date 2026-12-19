//! A session-bound offline queue. Never send a previous user's queue to a
//! different endpoint or merge it into the newly selected account.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use suyori_client_core::offline_queue::{OfflineMutation, OfflineProgressQueue};
use suyori_contracts::suyori::api::v1::Profile;
use tempfile::NamedTempFile;
use time::OffsetDateTime;

use super::connection::Controller;
use crate::DesktopError;
use crate::app::{EpisodeProgressInput, PlaybackProgress};

#[derive(Serialize, Deserialize)]
struct Record {
    server: String,
    user: String,
    queue: OfflineProgressQueue,
}

pub(super) struct Progress {
    server: String,
    path: Option<PathBuf>,
}

impl Progress {
    pub fn new(server: String, path: Option<PathBuf>) -> Self {
        Self { server, path }
    }

    pub fn restore(&self, controller: &mut Controller) -> Result<(), DesktopError> {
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

    fn persist(&self, controller: &Controller) -> Result<(), DesktopError> {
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
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory)?;
        let mut temp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(temp.as_file_mut(), &record)
            .map_err(|_| DesktopError::InvalidState("cannot store offline queue".into()))?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub async fn flush(&self, controller: &mut Controller) -> Result<(), DesktopError> {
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

    pub async fn submit(
        &self,
        controller: &mut Controller,
        sample: PlaybackProgress,
        online: bool,
    ) -> Result<(), DesktopError> {
        if online
            && controller.offline_queue().is_empty()
            && controller.report_current_progress(sample).await.is_ok()
        {
            return Ok(());
        }
        let Some(session) = controller.active_playback() else {
            return Ok(());
        };
        let input = EpisodeProgressInput {
            canonical_media_id: session.canonical_media_id.clone(),
            canonical_episode_id: session.canonical_episode_id.clone().unwrap_or_default(),
            watched: false,
            position_seconds: Some(sample.position_seconds),
            duration_seconds: Some(sample.duration_seconds),
            paused: sample.paused,
        };
        controller.queue_episode_progress(input, OffsetDateTime::now_utc())?;
        self.persist(controller)?;
        if online {
            self.flush(controller).await?;
        }
        Ok(())
    }
}

impl Record {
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
}
