//! Bounded async disk + in-memory LRU image cache for posters, backdrops,
//! episode stills, and cropped Trickplay preview tiles.
//!
//! Uses `hyper` + `rustls` (`aws-lc-rs`, zero OpenSSL) and decodes PNG/JPEG/WebP
//! off the UI thread into `Arc<gpui::RenderImage>`.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::RenderImage;
use http_body_util::{BodyExt as _, Empty};
use hyper::Request;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use image::{Frame, RgbaImage};
use rustls::pki_types::{CertificateDer, pem::PemObject};
use sha2::{Digest, Sha256};
use smallvec::SmallVec;
use tokio::runtime::Handle as TokioHandle;
use url::Url;

const MAX_MEMORY_BYTES: usize = 128 * 1024 * 1024;
const MAX_DISK_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// State of an image URL in [`ImageCache`].
#[derive(Clone)]
pub(crate) enum CachedImage {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

struct MemoryCache {
    entries: HashMap<String, (Arc<RenderImage>, usize, Option<Instant>)>,
    order: VecDeque<String>,
    total_bytes: usize,
    failed: HashSet<String>,
    in_flight: HashSet<String>,
    raw_sheets: HashMap<String, Arc<RgbaImage>>,
}

impl MemoryCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            failed: HashSet::new(),
            in_flight: HashSet::new(),
            raw_sheets: HashMap::new(),
        }
    }

    fn insert(
        &mut self,
        key: String,
        img: Arc<RenderImage>,
        bytes: usize,
        fade_start: Option<Instant>,
    ) {
        if self.entries.contains_key(&key) {
            return;
        }
        while self.total_bytes + bytes > MAX_MEMORY_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, old_bytes, _)) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            }
        }
        self.total_bytes += bytes;
        self.entries.insert(key.clone(), (img, bytes, fade_start));
        self.order.push_back(key);
    }
}

/// Thread-safe bounded async disk + memory artwork cache.
#[derive(Clone)]
pub(crate) struct ImageCache {
    inner: Arc<Mutex<MemoryCache>>,
    disk_dir: PathBuf,
    http: Client<
        hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
        Empty<hyper::body::Bytes>,
    >,
    runtime: TokioHandle,
    notify_tx: async_channel::Sender<()>,
}

impl ImageCache {
    /// Create a bounded artwork cache backed by `runtime` and optional custom CA bundle.
    pub(crate) fn new(
        runtime: TokioHandle,
        ca_file: Option<&Path>,
        notify_tx: async_channel::Sender<()>,
    ) -> Self {
        let disk_dir = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("suyori-desktop")
            .join("artwork");
        let _ = std::fs::create_dir_all(&disk_dir);

        let tls = build_tls_config(ca_file);
        let https = HttpsConnectorBuilder::new()
            .with_tls_config(tls)
            .https_or_http()
            .enable_http1()
            .enable_http2()
            .build();
        let http = Client::builder(TokioExecutor::new()).build(https);

        Self {
            inner: Arc::new(Mutex::new(MemoryCache::new())),
            disk_dir,
            http,
            runtime,
            notify_tx,
        }
    }

    /// Look up `url` along with its optional fade-in start instant for smooth `180ms` reveal.
    pub(crate) fn get_or_load_with_fade(&self, url: &str) -> (CachedImage, Option<Instant>) {
        if url.trim().is_empty() {
            return (CachedImage::Failed, None);
        }
        let Ok(mut cache) = self.inner.lock() else {
            return (CachedImage::Failed, None);
        };
        if let Some((img, _, fade_start)) = cache.entries.get(url) {
            return (CachedImage::Ready(img.clone()), *fade_start);
        }
        if cache.failed.contains(url) {
            return (CachedImage::Failed, None);
        }
        if !cache.in_flight.insert(url.to_owned()) {
            return (CachedImage::Loading, None);
        }
        drop(cache);
        self.spawn_fetch(url.to_owned(), false);
        (CachedImage::Loading, None)
    }

    /// True when any cached artwork is currently within its `180ms` opacity fade-in window.
    pub(crate) fn has_active_fade(&self, now: Instant, duration: Duration) -> bool {
        let Ok(cache) = self.inner.lock() else {
            return false;
        };
        cache.entries.values().any(|(_, _, started)| {
            started.is_some_and(|t| now.saturating_duration_since(t) < duration)
        })
    }

    /// Fetch a Trickplay sprite sheet and return a cropped `16:9` tile as `Arc<RenderImage>`.
    pub(crate) fn get_or_load_tile(
        &self,
        sheet_url: &str,
        col: u32,
        row: u32,
        tile_w: u32,
        tile_h: u32,
    ) -> CachedImage {
        if sheet_url.trim().is_empty() || tile_w == 0 || tile_h == 0 {
            return CachedImage::Failed;
        }
        let tile_key = format!("{sheet_url}#tile:{col}:{row}:{tile_w}x{tile_h}");
        let Ok(mut cache) = self.inner.lock() else {
            return CachedImage::Failed;
        };
        if let Some((img, _, _)) = cache.entries.get(&tile_key) {
            return CachedImage::Ready(img.clone());
        }
        if let Some(sheet) = cache.raw_sheets.get(sheet_url).cloned() {
            let x = col.saturating_mul(tile_w);
            let y = row.saturating_mul(tile_h);
            if x + tile_w <= sheet.width() && y + tile_h <= sheet.height() {
                let cropped = image::imageops::crop_imm(&*sheet, x, y, tile_w, tile_h).to_image();
                let bytes = (tile_w as usize) * (tile_h as usize) * 4;
                let render = rgba_to_render_image(cropped);
                cache.insert(tile_key, render.clone(), bytes, None);
                return CachedImage::Ready(render);
            }
            return CachedImage::Failed;
        }
        if cache.failed.contains(sheet_url) {
            return CachedImage::Failed;
        }
        if cache.in_flight.insert(sheet_url.to_owned()) {
            drop(cache);
            self.spawn_fetch(sheet_url.to_owned(), true);
        }
        CachedImage::Loading
    }

    /// Insert a pre-decoded RGBA image directly into memory cache (used by tests & local previews).
    #[cfg(test)]
    pub(crate) fn insert_rgba(&self, key: impl Into<String>, image: RgbaImage) {
        let key = key.into();
        let bytes = (image.width() as usize) * (image.height() as usize) * 4;
        let render = rgba_to_render_image(image);
        if let Ok(mut cache) = self.inner.lock() {
            cache.insert(key, render, bytes, None);
        }
    }

    fn spawn_fetch(&self, url: String, keep_raw_sheet: bool) {
        let inner = self.inner.clone();
        let disk_dir = self.disk_dir.clone();
        let http = self.http.clone();
        let notify = self.notify_tx.clone();
        self.runtime.spawn(async move {
            let result = fetch_and_decode(&http, &disk_dir, &url).await;
            if let Ok(mut cache) = inner.lock() {
                cache.in_flight.remove(&url);
                match result {
                    Ok(rgba) => {
                        let bytes = (rgba.width() as usize) * (rgba.height() as usize) * 4;
                        if keep_raw_sheet {
                            cache.raw_sheets.insert(url.clone(), Arc::new(rgba.clone()));
                        }
                        let render = rgba_to_render_image(rgba);
                        cache.insert(url, render, bytes, Some(Instant::now()));
                    }
                    Err(()) => {
                        cache.failed.insert(url);
                    }
                }
            }
            let _ = notify.try_send(());
        });
    }
}

fn rgba_to_render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    // GPUI's `RenderImage` expects BGRA pixel order (`image::Frame` backed by BGRA bytes).
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut frames = SmallVec::new();
    frames.push(Frame::new(rgba));
    Arc::new(RenderImage::new(frames))
}

async fn fetch_and_decode(
    http: &Client<
        hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
        Empty<hyper::body::Bytes>,
    >,
    disk_dir: &Path,
    url: &str,
) -> Result<RgbaImage, ()> {
    if let Ok(parsed) = Url::parse(url)
        && parsed.scheme() == "file"
        && let Ok(path) = parsed.to_file_path()
    {
        let raw = tokio::fs::read(&path).await.map_err(|_| ())?;
        return decode_image_bytes(raw).await;
    }

    let disk_path = disk_cache_path(disk_dir, url);
    if let Ok(raw) = tokio::fs::read(&disk_path).await
        && let Ok(img) = decode_image_bytes(raw).await
    {
        return Ok(img);
    }

    let parsed = Url::parse(url).map_err(|_| ())?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(());
    }
    let req = Request::builder()
        .method("GET")
        .uri(url)
        .header("user-agent", "suyori-desktop/0.1")
        .body(Empty::new())
        .map_err(|_| ())?;
    let resp = tokio::time::timeout(Duration::from_secs(12), http.request(req))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    if !resp.status().is_success() {
        return Err(());
    }
    let body = resp.into_body().collect().await.map_err(|_| ())?.to_bytes();
    if body.is_empty() || body.len() > MAX_IMAGE_BYTES {
        return Err(());
    }
    let raw = body.to_vec();
    let img = decode_image_bytes(raw.clone()).await?;
    let _ = write_disk_bounded(disk_dir, &disk_path, &raw);
    Ok(img)
}

async fn decode_image_bytes(raw: Vec<u8>) -> Result<RgbaImage, ()> {
    tokio::task::spawn_blocking(move || {
        image::load_from_memory(&raw)
            .map(|img| img.into_rgba8())
            .map_err(|_| ())
    })
    .await
    .map_err(|_| ())?
}

fn disk_cache_path(disk_dir: &Path, url: &str) -> PathBuf {
    let digest = Sha256::digest(url.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    disk_dir.join(format!("{hex}.img"))
}

fn write_disk_bounded(disk_dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::create_dir_all(disk_dir);
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(disk_dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                let len = meta.len();
                total += len;
                let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                files.push((entry.path(), len, mtime));
            }
        }
    }
    if total + bytes.len() as u64 > MAX_DISK_BYTES {
        files.sort_by_key(|(_, _, mtime)| *mtime);
        for (old_path, len, _) in files {
            if total + bytes.len() as u64 <= MAX_DISK_BYTES {
                break;
            }
            if std::fs::remove_file(&old_path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
    std::fs::write(path, bytes)
}

fn build_tls_config(ca_file: Option<&Path>) -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(path) = ca_file
        && let Ok(pem) = std::fs::read(path)
    {
        for cert in CertificateDer::pem_slice_iter(&pem).flatten() {
            let _ = roots.add(cert);
        }
    } else {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    match rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
    {
        Ok(builder) => builder.with_root_certificates(roots).with_no_client_auth(),
        Err(_) => rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .map(|b| {
                b.with_root_certificates(rustls::RootCertStore::empty())
                    .with_no_client_auth()
            })
            .unwrap_or_else(|_| unreachable!("aws-lc-rs always supports TLS 1.3 and TLS 1.2")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_cache_returns_inserted_rgba_image() {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let (tx, _rx) = async_channel::bounded(1);
        let cache = ImageCache::new(rt.handle().clone(), None, tx);
        let img = RgbaImage::from_pixel(4, 4, image::Rgba([0x38, 0xBD, 0xF8, 0xFF]));
        cache.insert_rgba("https://example.test/poster.png", img);
        assert!(matches!(
            cache.get_or_load_with_fade("https://example.test/poster.png"),
            (CachedImage::Ready(_), None)
        ));
    }
}
