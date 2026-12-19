#![forbid(unsafe_code)]

use crate::DesktopError;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// Loopback HTTP listener bound to `127.0.0.1:0` for OIDC Authorization Code + PKCE callbacks.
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

impl LoopbackCallbackListener {
    /// Bind an ephemeral loopback port (`127.0.0.1:0`) for receiving an OIDC redirect.
    pub async fn bind() -> Result<Self, DesktopError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            callback_path: "/callback".to_owned(),
        })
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
}
