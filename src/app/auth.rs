#![forbid(unsafe_code)]

use super::DesktopAppController;
use crate::DesktopError;
use suyori_client_core::session::{PkcePair, SessionTracker};
use suyori_contracts::connectrpc::client::ClientTransport;
use suyori_contracts::suyori::api::v1::{
    AuthProviderInfo, BeginDeviceLoginRequest, BeginDeviceLoginResponse, BeginLoginRequest,
    FinishLoginRequest, ListAuthProvidersRequest, PollDeviceLoginRequest, RefreshSessionRequest,
    UserAccount,
};

/// Pending OIDC Authorization Code + PKCE transaction returned by [`DesktopAppController::begin_oidc_login`].
#[derive(Clone)]
pub struct PendingOidcLogin {
    /// Identity provider plugin identifier.
    pub plugin_id: String,
    /// Loopback redirect URI sent to `BeginLogin`.
    pub redirect_uri: String,
    /// Browser authorization URL to open for the user.
    pub authorization_url: String,
    /// Anti-CSRF state value to validate on callback.
    pub state: String,
    /// PKCE S256 verifier/challenge pair (`verifier` redacted in `Debug`).
    pub pkce: PkcePair,
}

/// Result of polling an RFC 8628 Device Code authorization session.
#[derive(Debug, Clone)]
pub enum DeviceLoginPollOutcome {
    /// Authorization is still awaiting user confirmation on another device.
    Pending,
    /// Device sign-in succeeded and the desktop session is now authenticated.
    Authenticated {
        /// Authenticated account summary.
        user: UserAccount,
    },
}

impl<T> DesktopAppController<T>
where
    T: ClientTransport + Clone,
    <T::ResponseBody as suyori_contracts::connectrpc::http_body::Body>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>>,
{
    /// List configured authentication providers advertised by `AuthService`.
    pub async fn list_auth_providers(&self) -> Result<Vec<AuthProviderInfo>, DesktopError> {
        let resp = self
            .client
            .auth()
            .list_auth_providers(ListAuthProvidersRequest::default())
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.ListAuthProviders",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp.providers)
    }

    /// Initiate an OIDC Authorization Code + PKCE (S256) login transaction.
    pub async fn begin_oidc_login(
        &self,
        plugin_id: impl Into<String>,
        redirect_uri: impl Into<String>,
    ) -> Result<PendingOidcLogin, DesktopError> {
        let plugin_id = plugin_id.into();
        let redirect_uri = redirect_uri.into();
        let pkce = PkcePair::generate()?;

        let resp = self
            .client
            .auth()
            .begin_login(BeginLoginRequest {
                plugin_id: plugin_id.clone(),
                redirect_uri: redirect_uri.clone(),
                code_challenge: pkce.challenge().to_owned(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.BeginLogin",
                message: err.to_string(),
            })?
            .into_owned();

        Ok(PendingOidcLogin {
            plugin_id,
            redirect_uri,
            authorization_url: resp.authorization_url,
            state: resp.state,
            pkce,
        })
    }

    /// Complete an OIDC PKCE login after receiving `code` and `state` from the loopback listener.
    pub async fn finish_oidc_login(
        &mut self,
        pending: &PendingOidcLogin,
        code: impl Into<String>,
        state: impl Into<String>,
    ) -> Result<UserAccount, DesktopError> {
        let state = state.into();
        if state != pending.state {
            return Err(DesktopError::Auth(
                "OIDC state parameter does not match pending login".to_owned(),
            ));
        }

        let resp = self
            .client
            .auth()
            .finish_login(FinishLoginRequest {
                plugin_id: pending.plugin_id.clone(),
                code: code.into(),
                state,
                redirect_uri: pending.redirect_uri.clone(),
                code_verifier: pending.pkce.verifier().to_owned(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.FinishLogin",
                message: err.to_string(),
            })?
            .into_owned();

        let tokens = resp
            .tokens
            .into_option()
            .ok_or_else(|| DesktopError::Auth("FinishLogin response missing tokens".to_owned()))?;
        let user = resp
            .user
            .into_option()
            .ok_or_else(|| DesktopError::Auth("FinishLogin response missing user".to_owned()))?;

        self.apply_authenticated_session(SessionTracker::from_proto(&tokens)?, user.clone())?;
        Ok(user)
    }

    /// Start an RFC 8628 Device Code authorization flow.
    pub async fn begin_device_login(
        &self,
        plugin_id: impl Into<String>,
    ) -> Result<BeginDeviceLoginResponse, DesktopError> {
        let resp = self
            .client
            .auth()
            .begin_device_login(BeginDeviceLoginRequest {
                plugin_id: plugin_id.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.BeginDeviceLogin",
                message: err.to_string(),
            })?
            .into_owned();
        Ok(resp)
    }

    /// Poll an active Device Code login session; attaches bearer tokens automatically upon completion.
    pub async fn poll_device_login(
        &mut self,
        plugin_id: impl Into<String>,
        device_code: impl Into<String>,
    ) -> Result<DeviceLoginPollOutcome, DesktopError> {
        let resp = self
            .client
            .auth()
            .poll_device_login(PollDeviceLoginRequest {
                plugin_id: plugin_id.into(),
                device_code: device_code.into(),
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.PollDeviceLogin",
                message: err.to_string(),
            })?
            .into_owned();

        if resp.pending {
            return Ok(DeviceLoginPollOutcome::Pending);
        }

        let tokens = resp.tokens.into_option().ok_or_else(|| {
            DesktopError::Auth("completed PollDeviceLogin response missing tokens".to_owned())
        })?;
        let user = resp.user.into_option().ok_or_else(|| {
            DesktopError::Auth("completed PollDeviceLogin response missing user".to_owned())
        })?;

        self.apply_authenticated_session(SessionTracker::from_proto(&tokens)?, user.clone())?;
        Ok(DeviceLoginPollOutcome::Authenticated { user })
    }

    /// Ensure the controller's active [`SessionTracker`] has a non-expired bearer token,
    /// rotating via `AuthService.RefreshSession` when within its refresh leeway.
    pub async fn ensure_fresh_session(&mut self) -> Result<(), DesktopError> {
        let now = time::OffsetDateTime::now_utc();
        let Some(tracker) = self.session.as_ref() else {
            return Err(DesktopError::Auth("Sign-in required".to_owned()));
        };
        if !tracker.needs_refresh(now) {
            return Ok(());
        }
        let refresh_token = tracker
            .refresh_token()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| DesktopError::Auth("Session expired; please sign in again.".to_owned()))?
            .to_owned();
        let resp = self
            .client
            .auth()
            .refresh_session(RefreshSessionRequest {
                refresh_token,
                ..Default::default()
            })
            .await
            .map_err(|err| DesktopError::Rpc {
                method: "AuthService.RefreshSession",
                message: err.to_string(),
            })?
            .into_owned();
        let tokens = resp.tokens.into_option().ok_or_else(|| {
            DesktopError::Auth("RefreshSession response missing tokens".to_owned())
        })?;
        let updated = SessionTracker::from_proto(&tokens)?;
        let authed = self.client.with_bearer_token(updated.access_token())?;
        self.client = authed;
        self.session = Some(updated);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn apply_device_session_for_test(
        &mut self,
        tracker: SessionTracker,
        user: UserAccount,
    ) -> Result<(), DesktopError> {
        self.apply_authenticated_session(tracker, user)
    }

    fn apply_authenticated_session(
        &mut self,
        tracker: SessionTracker,
        user: UserAccount,
    ) -> Result<(), DesktopError> {
        let authed = self.client.with_bearer_token(tracker.access_token())?;
        self.client = authed;
        self.session = Some(tracker);
        self.account = Some(user);
        Ok(())
    }
}
