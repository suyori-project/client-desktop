#![forbid(unsafe_code)]

use crate::DesktopError;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// Environment variable overriding the optional fixed OIDC loopback callback port.
pub const OIDC_LOOPBACK_PORT_ENV: &str = "SUYORI_OIDC_LOOPBACK_PORT";

const MIN_LOOPBACK_PORT: u16 = 1024;
const MAX_LOOPBACK_PORT: u16 = u16::MAX;

/// Loopback HTTP listener bound to `127.0.0.1` for OIDC Authorization Code + PKCE callbacks.
pub struct LoopbackCallbackListener {
    listener: TcpListener,
    local_addr: SocketAddr,
    callback_path: String,
}

/// Extracted `code` and `state` query parameters returned by an OIDC loopback redirect.
#[derive(Clone, PartialEq, Eq)]
pub struct LoopbackCallbackResult {
    /// Authorization code issued by the identity provider.
    pub code: String,
    /// Anti-CSRF state token echoed back from `BeginLogin`.
    pub state: String,
}

/// Validate that a fixed loopback callback port is unprivileged (`1024..=65535`).
pub fn validate_loopback_port(port: u16) -> Result<u16, DesktopError> {
    if port < MIN_LOOPBACK_PORT {
        return Err(DesktopError::Auth(format!(
            "Invalid sign-in port {port}. Use a port between {MIN_LOOPBACK_PORT} and {MAX_LOOPBACK_PORT}."
        )));
    }
    Ok(port)
}

/// Parse and validate a fixed loopback callback port string (`1024..=65535`).
pub fn parse_loopback_port(raw: &str) -> Result<u16, DesktopError> {
    let trimmed = raw.trim();
    let port = trimmed.parse::<u16>().map_err(|_| {
        DesktopError::Auth(format!(
            "Invalid sign-in port `{trimmed}`. Use a port between {MIN_LOOPBACK_PORT} and {MAX_LOOPBACK_PORT}."
        ))
    })?;
    validate_loopback_port(port)
}

/// Resolve the effective optional fixed port, giving `SUYORI_OIDC_LOOPBACK_PORT` precedence
/// over a config-file value when set and non-empty.
pub fn resolve_loopback_port(
    env_value: Option<&str>,
    configured: Option<u16>,
) -> Result<Option<u16>, DesktopError> {
    if let Some(raw) = env_value.map(str::trim).filter(|s| !s.is_empty()) {
        return parse_loopback_port(raw).map(Some);
    }
    configured.map(validate_loopback_port).transpose()
}

fn configured_loopback_port(configured: Option<u16>) -> Result<Option<u16>, DesktopError> {
    let env_value = match std::env::var(OIDC_LOOPBACK_PORT_ENV) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(DesktopError::Auth(format!(
                "Invalid sign-in port in {OIDC_LOOPBACK_PORT_ENV}. Use a port between {MIN_LOOPBACK_PORT} and {MAX_LOOPBACK_PORT}."
            )));
        }
    };
    resolve_loopback_port(env_value.as_deref(), configured)
}

impl LoopbackCallbackListener {
    /// Bind an ephemeral loopback port (`127.0.0.1:0`) for receiving an OIDC redirect.
    pub async fn bind() -> Result<Self, DesktopError> {
        Self::bind_port(None).await
    }

    /// Bind an optional fixed unprivileged loopback port (`127.0.0.1:<port>`), or an
    /// ephemeral loopback port (`127.0.0.1:0`) when `port` is `None`.
    pub async fn bind_port(port: Option<u16>) -> Result<Self, DesktopError> {
        let validated = port.map(validate_loopback_port).transpose()?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, validated.unwrap_or(0)));
        let listener = TcpListener::bind(addr).await.map_err(|err| match validated {
            Some(fixed) if err.kind() == ErrorKind::AddrInUse => DesktopError::Auth(format!(
                "Sign-in port {fixed} is already in use. Close the app using it or choose a different port."
            )),
            Some(fixed) => DesktopError::Auth(format!(
                "Couldn't start sign-in on port {fixed}. Choose a different port and try again."
            )),
            None => DesktopError::Io(err),
        })?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            callback_path: "/callback".to_owned(),
        })
    }

    /// Bind using `SUYORI_OIDC_LOOPBACK_PORT` (when set and non-empty), otherwise `configured`,
    /// falling back to an ephemeral loopback port (`127.0.0.1:0`).
    pub async fn bind_configured(configured: Option<u16>) -> Result<Self, DesktopError> {
        let port = configured_loopback_port(configured)?;
        Self::bind_port(port).await
    }

    /// Return the exact redirect URI registered with `AuthService.BeginLogin`.
    pub fn redirect_uri(&self) -> String {
        format!("http://{}{}", self.local_addr, self.callback_path)
    }

    /// Return the bound loopback socket address (`127.0.0.1:<port>`).
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Wait for a single HTTP GET callback matching `expected_state`, respond with a clean HTML
    /// confirmation page, and return the extracted authorization code.
    pub async fn wait_for_callback(
        self,
        expected_state: &str,
        timeout: Duration,
    ) -> Result<LoopbackCallbackResult, DesktopError> {
        let (mut stream, _peer) = tokio::time::timeout(timeout, self.listener.accept())
            .await
            .map_err(|_| DesktopError::Auth("OIDC loopback callback timed out".to_owned()))??;

        // A browser request can span TCP segments. Bound the request line
        // and the read time without assuming it arrived in one packet.
        let mut line = String::new();
        let mut reader = BufReader::new((&mut stream).take(8192));
        tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
            .await
            .map_err(|_| DesktopError::Auth("callback request timed out".into()))??;
        let result = parse_callback(&line, &self.callback_path, expected_state);
        let (status, message) = if result.is_ok() {
            (
                "200 OK",
                "Suyori received the sign-in callback. You can close this tab.",
            )
        } else {
            (
                "400 Bad Request",
                "Sign-in could not be verified. Restart sign-in in Suyori.",
            )
        };
        write_http_response(&mut stream, status, message).await?;
        result
    }
}

fn parse_callback(
    line: &str,
    path: &str,
    expected_state: &str,
) -> Result<LoopbackCallbackResult, DesktopError> {
    let invalid = || DesktopError::Auth("invalid OIDC callback".into());
    let mut parts = line.strip_suffix("\r\n").ok_or_else(invalid)?.split(' ');
    let (Some("GET"), Some(target), Some("HTTP/1.1" | "HTTP/1.0"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    let (route, query) = target.split_once('?').ok_or_else(invalid)?;
    if route != path || expected_state.is_empty() {
        return Err(invalid());
    }
    let (mut code, mut state) = (None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "code" if code.is_none() && !value.is_empty() => code = Some(value.into_owned()),
            "state" if state.is_none() && value == expected_state => {
                state = Some(value.into_owned())
            }
            "code" | "state" | "error" => return Err(invalid()),
            _ => {}
        }
    }
    Ok(LoopbackCallbackResult {
        code: code.ok_or_else(invalid)?,
        state: state.ok_or_else(invalid)?,
    })
}

async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    message: &str,
) -> Result<(), DesktopError> {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Suyori Desktop</title></head><body><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncation_duplicates_and_provider_errors() {
        let callback = |line| parse_callback(line, "/callback", "expected");
        for line in [
            "GET /callback?code=x&state=expected HTTP/1.1",
            "GET /callback?code=x&code=y&state=expected HTTP/1.1\r\n",
            "GET /callback?code=x&state=expected&state=other HTTP/1.1\r\n",
            "GET /callback?error=denied&code=x&state=expected HTTP/1.1\r\n",
        ] {
            assert!(callback(line).is_err());
        }
        let accepted = callback("GET /callback?code=a%2Bb&state=expected HTTP/1.1\r\n");
        assert_eq!(accepted.ok().map(|r| r.code).as_deref(), Some("a+b"));
    }

    #[tokio::test]
    async fn binds_ephemeral_loopback_port_by_default() {
        let listener = LoopbackCallbackListener::bind()
            .await
            .expect("bind ephemeral loopback");
        let addr = listener.local_addr();
        assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(addr.port(), 0);
        assert_eq!(
            listener.redirect_uri(),
            format!("http://127.0.0.1:{}/callback", addr.port())
        );

        let none_listener = LoopbackCallbackListener::bind_port(None)
            .await
            .expect("bind None as ephemeral loopback");
        assert_eq!(none_listener.local_addr().ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(none_listener.local_addr().port(), 0);
    }

    #[tokio::test]
    async fn binds_configured_fixed_loopback_port() {
        // Reserve an available unprivileged port, then release it to test deterministic binding.
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("probe free port");
        let port = probe.local_addr().expect("probe addr").port();
        drop(probe);

        let listener = LoopbackCallbackListener::bind_port(Some(port))
            .await
            .expect("bind fixed loopback port");
        assert_eq!(
            listener.local_addr(),
            SocketAddr::from((Ipv4Addr::LOCALHOST, port))
        );
        assert_eq!(
            listener.redirect_uri(),
            format!("http://127.0.0.1:{port}/callback")
        );
    }

    #[tokio::test]
    async fn rejects_invalid_loopback_ports() {
        for port in [0, 1, 80, 443, 1023] {
            let err = LoopbackCallbackListener::bind_port(Some(port))
                .await
                .err()
                .expect("privileged or zero port must be rejected");
            let msg = err.to_string();
            assert!(
                msg.contains("1024") && msg.contains("65535"),
                "unexpected: {msg}"
            );
        }

        for raw in ["0", "80", "1023", "65536", "-1", "abc", "12.34", ""] {
            let err = parse_loopback_port(raw).expect_err("invalid string must be rejected");
            let msg = err.to_string();
            assert!(
                msg.contains("1024") && msg.contains("65535"),
                "unexpected for {raw:?}: {msg}"
            );
        }

        assert_eq!(parse_loopback_port("1024").ok(), Some(1024));
        assert_eq!(parse_loopback_port(" 8765 ").ok(), Some(8765));
        assert_eq!(parse_loopback_port("65535").ok(), Some(65535));
    }

    #[test]
    fn resolves_env_precedence_over_config() {
        assert_eq!(resolve_loopback_port(None, None).ok().flatten(), None);
        assert_eq!(resolve_loopback_port(Some(""), None).ok().flatten(), None);
        assert_eq!(
            resolve_loopback_port(Some("   "), Some(8765))
                .ok()
                .flatten(),
            Some(8765)
        );
        assert_eq!(
            resolve_loopback_port(Some("9123"), Some(8765))
                .ok()
                .flatten(),
            Some(9123)
        );
        assert!(resolve_loopback_port(Some("80"), Some(8765)).is_err());
        assert!(resolve_loopback_port(None, Some(80)).is_err());
    }

    #[tokio::test]
    async fn reports_clear_error_when_fixed_port_is_in_use() {
        let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("occupy loopback port");
        let port = occupied.local_addr().expect("occupied addr").port();

        let err = LoopbackCallbackListener::bind_port(Some(port))
            .await
            .err()
            .expect("second bind on occupied fixed port must fail");
        match err {
            DesktopError::Auth(message) => {
                assert!(
                    message.contains(&port.to_string()) && message.contains("already in use"),
                    "unexpected error message: {message}"
                );
            }
            other => panic!("expected DesktopError::Auth, got: {other:?}"),
        }
    }
}
