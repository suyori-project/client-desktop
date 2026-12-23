//! Async staging of server-mediated `/media/` external ASS fonts for `libmpv`.
//!
//! Validates every font URL against the authenticated server's `/media/` origin
//! before issuing any HTTP request so upstream providers or CDNs are never contacted.

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Empty};
use hyper::Request;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use tempfile::TempDir;
use url::Url;

use super::state::validate_relay_media_url;
use crate::DesktopError;

const MAX_EXTERNAL_FONTS: usize = 16;
const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
const FONT_FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Fetch and stage validated `/media/` font attachments into a temporary directory
/// suitable for `libmpv`'s `sub-fonts-dir` option.
///
/// Returns `Ok(None)` when `font_urls` is empty. Rejects any cross-origin or
/// non-`/media/` URL before issuing a network request.
pub(crate) async fn stage_relay_fonts(
    server_origin: &str,
    font_urls: &[String],
    ca_file: Option<&Path>,
) -> Result<Option<Arc<TempDir>>, DesktopError> {
    if font_urls.is_empty() {
        return Ok(None);
    }
    let mut validated = Vec::with_capacity(font_urls.len().min(MAX_EXTERNAL_FONTS));
    for raw in font_urls.iter().take(MAX_EXTERNAL_FONTS) {
        validated.push(validate_relay_media_url(server_origin, raw)?);
    }

    let dir = TempDir::new()?;
    let client = build_http_client(ca_file)?;
    let mut staged = 0usize;

    for (idx, url) in validated.iter().enumerate() {
        let req = Request::builder()
            .method("GET")
            .uri(url.as_str())
            .header("user-agent", "suyori-desktop/0.1")
            .body(Empty::<hyper::body::Bytes>::new())
            .map_err(|_| DesktopError::Mpv("invalid /media/ font request".into()))?;
        let Ok(Ok(resp)) = tokio::time::timeout(FONT_FETCH_TIMEOUT, client.request(req)).await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(collected) = resp.into_body().collect().await else {
            continue;
        };
        let bytes = collected.to_bytes();
        if bytes.is_empty() || bytes.len() > MAX_FONT_BYTES {
            continue;
        }
        let ext = font_extension(url);
        let target = dir.path().join(format!("relay-font-{idx:02}.{ext}"));
        if tokio::fs::write(&target, &bytes).await.is_ok() {
            staged += 1;
        }
    }

    if staged == 0 {
        return Ok(None);
    }
    Ok(Some(Arc::new(dir)))
}

fn font_extension(url: &str) -> &'static str {
    let lower = Url::parse(url)
        .ok()
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_default();
    if lower.ends_with(".otf") {
        "otf"
    } else if lower.ends_with(".ttc") {
        "ttc"
    } else if lower.ends_with(".woff2") {
        "woff2"
    } else {
        "ttf"
    }
}

fn build_http_client(
    ca_file: Option<&Path>,
) -> Result<
    Client<
        hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
        Empty<hyper::body::Bytes>,
    >,
    DesktopError,
> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(path) = ca_file {
        let pem = std::fs::read(path)?;
        for cert in CertificateDer::pem_slice_iter(&pem) {
            let der = cert.map_err(|_| DesktopError::Mpv("invalid CA certificate".into()))?;
            roots
                .add(der)
                .map_err(|_| DesktopError::Mpv("failed to trust CA certificate".into()))?;
        }
    } else {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| DesktopError::Mpv("TLS configuration failed".into()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let https = HttpsConnectorBuilder::new()
        .with_tls_config(tls)
        .https_or_http()
        .enable_http1()
        .enable_http2()
        .build();
    Ok(Client::builder(TokioExecutor::new()).build(https))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_cross_origin_font_urls_before_network_io() {
        let err = stage_relay_fonts(
            "https://suyori.example.org",
            &["https://cdn.example.org/media/fonts/a.ttf".to_owned()],
            None,
        )
        .await
        .expect_err("must reject cross-origin font");
        assert!(err.to_string().contains("/media/"));
    }
}
