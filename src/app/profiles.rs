//! Profile management, playback preferences, and tracker OAuth linking RPCs.

#![forbid(unsafe_code)]

use suyori_contracts::buffa::MessageField;
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    CompleteProfileTrackerOAuthRequest, CreateProfileRequest, DeleteProfileRequest,
    PlaybackPreferences, Profile, StartProfileTrackerOAuthRequest,
    StartProfileTrackerOAuthResponse, TrackerLinkSummary, UnlinkProfileTrackerRequest,
    UpdatePlaybackPreferencesRequest, UpdateProfileRequest,
};

use super::DesktopAppController;
use crate::DesktopError;

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// Update the active profile's playback preferences and refresh the cached profile list.
    pub async fn update_playback_preferences(
        &mut self,
        preferences: PlaybackPreferences,
    ) -> Result<Profile, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .profiles()
            .update_playback_preferences(UpdatePlaybackPreferencesRequest {
                profile_id: profile_id.clone(),
                preferences: MessageField::some(preferences),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.UpdatePlaybackPreferences",
                message: err.to_string(),
            })?
            .into_owned();
        let updated = resp
            .profile
            .into_option()
            .ok_or_else(|| DesktopError::Rpc {
                method: "ProfileService.UpdatePlaybackPreferences",
                message: "missing updated profile".to_owned(),
            })?;
        self.replace_cached_profile(&updated);
        Ok(updated)
    }

    /// Create a new profile for the authenticated account.
    pub async fn create_profile(
        &mut self,
        name: impl Into<String>,
    ) -> Result<Profile, DesktopError> {
        let resp = self
            .client
            .profiles()
            .create_profile(CreateProfileRequest {
                name: name.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.CreateProfile",
                message: err.to_string(),
            })?
            .into_owned();
        let profile = resp
            .profile
            .into_option()
            .ok_or_else(|| DesktopError::Rpc {
                method: "ProfileService.CreateProfile",
                message: "missing created profile".to_owned(),
            })?;
        self.profiles.push(profile.clone());
        Ok(profile)
    }

    /// Rename a profile or mark it as default.
    pub async fn update_profile(
        &mut self,
        profile_id: impl Into<String>,
        name: Option<String>,
        make_default: bool,
    ) -> Result<Profile, DesktopError> {
        let resp = self
            .client
            .profiles()
            .update_profile(UpdateProfileRequest {
                profile_id: profile_id.into(),
                name,
                make_default,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.UpdateProfile",
                message: err.to_string(),
            })?
            .into_owned();
        let updated = resp
            .profile
            .into_option()
            .ok_or_else(|| DesktopError::Rpc {
                method: "ProfileService.UpdateProfile",
                message: "missing updated profile".to_owned(),
            })?;
        if make_default {
            for p in &mut self.profiles {
                p.is_default = p.profile_id == updated.profile_id;
            }
        }
        self.replace_cached_profile(&updated);
        Ok(updated)
    }

    /// Delete an owned non-default profile.
    pub async fn delete_profile(
        &mut self,
        profile_id: impl Into<String>,
    ) -> Result<(), DesktopError> {
        let profile_id = profile_id.into();
        self.client
            .profiles()
            .delete_profile(DeleteProfileRequest {
                profile_id: profile_id.clone(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.DeleteProfile",
                message: err.to_string(),
            })?;
        self.profiles.retain(|p| p.profile_id != profile_id);
        Ok(())
    }

    /// Begin self-service tracker OAuth linking for the active profile.
    pub async fn start_tracker_oauth(
        &self,
        plugin_id: impl Into<String>,
        redirect_uri: impl Into<String>,
    ) -> Result<StartProfileTrackerOAuthResponse, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .profiles()
            .start_profile_tracker_o_auth(StartProfileTrackerOAuthRequest {
                profile_id,
                plugin_id: plugin_id.into(),
                redirect_uri: redirect_uri.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.StartProfileTrackerOAuth",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    /// Finish self-service tracker OAuth linking after loopback callback.
    pub async fn complete_tracker_oauth(
        &self,
        plugin_id: impl Into<String>,
        code: impl Into<String>,
        state: impl Into<String>,
        redirect_uri: impl Into<String>,
    ) -> Result<TrackerLinkSummary, DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        let resp = self
            .client
            .profiles()
            .complete_profile_tracker_o_auth(CompleteProfileTrackerOAuthRequest {
                profile_id,
                plugin_id: plugin_id.into(),
                code: code.into(),
                state: state.into(),
                redirect_uri: redirect_uri.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.CompleteProfileTrackerOAuth",
                message: err.to_string(),
            })?
            .into_owned();
        resp.link.into_option().ok_or_else(|| DesktopError::Rpc {
            method: "ProfileService.CompleteProfileTrackerOAuth",
            message: "missing tracker link summary".to_owned(),
        })
    }

    /// Unlink a tracker plugin from the active profile.
    pub async fn unlink_tracker(&self, plugin_id: impl Into<String>) -> Result<(), DesktopError> {
        let profile_id = self.require_active_profile_id()?.to_owned();
        self.client
            .profiles()
            .unlink_profile_tracker(UnlinkProfileTrackerRequest {
                profile_id,
                plugin_id: plugin_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "ProfileService.UnlinkProfileTracker",
                message: err.to_string(),
            })?;
        Ok(())
    }

    fn replace_cached_profile(&mut self, updated: &Profile) {
        if let Some(slot) = self
            .profiles
            .iter_mut()
            .find(|p| p.profile_id == updated.profile_id)
        {
            *slot = updated.clone();
        }
    }
}
