//! Declarative GPUI user interface, design tokens, artwork pipeline, and window lifecycle.

#![forbid(unsafe_code)]

pub(crate) mod components;
pub(crate) mod config;
pub(crate) mod format;
pub(crate) mod format_stream;
pub(crate) mod icons;
pub(crate) mod image_cache;
pub(crate) mod player;
pub(crate) mod probe_view;
pub(crate) mod progress;
pub(crate) mod session_store;
pub(crate) mod shell;
pub(crate) mod stability;
pub(crate) mod theme;
pub(crate) mod views;
pub(crate) mod worker;
pub(crate) mod worker_ops;
#[cfg(test)]
mod worker_tests;
pub(crate) mod worker_types;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Point, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};

use suyori_client_core::playback::PlaybackContinuation;

use crate::DesktopError;
use crate::app::{ActivePlaybackSession, PlaybackProgress};
use crate::video::VideoSource;
use icons::SuyoriAssets;
use probe_view::run_compositor_probe;
use shell::RootView;

/// User-selected Public API, trust roots, and queue location.
#[derive(Clone)]
pub struct Settings {
    /// HTTPS Public API base URL.
    pub server_url: String,
    /// Identifier advertised during stream selection.
    pub client_id: String,
    /// Optional trusted CA bundle in PEM format.
    pub ca_file: Option<std::path::PathBuf>,
    /// Optional per-user file for pending offline progress.
    pub queue_file: Option<std::path::PathBuf>,
    /// Optional fixed unprivileged loopback port (`1024..=65535`) for OIDC callbacks.
    pub oidc_loopback_port: Option<u16>,
}

/// Run the declarative GPUI desktop application on the main thread until the user closes it.
pub fn run(settings: Settings) -> Result<(), DesktopError> {
    let startup_err: Rc<RefCell<Option<DesktopError>>> = Rc::new(RefCell::new(None));
    let err_slot = startup_err.clone();

    gpui::application()
        .with_assets(SuyoriAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::new(Point::default(), size(px(1440.0), px(900.0)));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(640.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Suyori".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            };
            let err_inner = err_slot.clone();
            let opened = cx.open_window(options, move |window, cx| {
                let root = cx.new(|cx| match RootView::new(settings, cx) {
                    Ok(view) => view,
                    Err(err) => {
                        *err_inner.borrow_mut() = Some(err);
                        cx.quit();
                        // Unreachable in practice because `cx.quit()` exits; panic-free fallback
                        // requires a valid instance only if `VideoPlayer::new` failed.
                        std::process::exit(1);
                    }
                });
                let close_weak = root.downgrade();
                window.on_window_should_close(cx, move |_window, cx| {
                    if let Some(ent) = close_weak.upgrade() {
                        ent.update(cx, |view, cx| view.shutdown_for_close(cx));
                    }
                    true
                });
                let quit_weak = root.downgrade();
                cx.on_app_quit(move |cx| {
                    if let Some(ent) = quit_weak.upgrade() {
                        ent.update(cx, |view, cx| view.shutdown_for_close(cx));
                    }
                    async {}
                })
                .detach();
                root
            });
            if let Err(err) = opened {
                *err_slot.borrow_mut() = Some(DesktopError::Compositor(err.to_string()));
                cx.quit();
                return;
            }
            cx.activate(true);
        });

    if let Some(err) = startup_err.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}

/// Decode the native playback fixture in a real GPUI window and measure zero-copy
/// GPU composition, alpha-blended GPUI overlays, styled ASS subtitles, resize,
/// seeking, and clean session teardown.
pub fn verify_compositor(path: &Path) -> Result<serde_json::Value, DesktopError> {
    let evidence = run_compositor_probe(VideoSource::Local(path.to_path_buf()), None)?;
    Ok(serde_json::json!({
        "seamless_scene_graph_verified": true,
        "playback": evidence,
    }))
}

/// Verify a resolved server-mediated `/media/` HEVC + ASS fixture with the exact same
/// zero-copy GPU loading path used by the interactive Cinema Player.
pub fn verify_stream(
    session: &ActivePlaybackSession,
    ca: Option<&Path>,
) -> Result<PlaybackProgress, DesktopError> {
    let evidence = verify_relay_stream(session, None, ca)?;
    Ok(PlaybackProgress {
        position_seconds: evidence.position_seconds,
        duration_seconds: evidence.duration_seconds,
        paused: true,
    })
}

/// Verify a resolved server-mediated `/media/` playback session with optional failover
/// continuation in a real GPUI window, returning structured verification JSON evidence.
pub fn verify_relay_session(
    session: &ActivePlaybackSession,
    continuation: Option<PlaybackContinuation>,
    ca: Option<&Path>,
) -> Result<serde_json::Value, DesktopError> {
    let evidence = verify_relay_stream(session, continuation, ca)?;
    Ok(serde_json::json!({
        "seamless_scene_graph_verified": true,
        "playback": evidence,
    }))
}

/// Verify a resolved server-mediated `/media/` stream in a real GPUI window,
/// including external `/media/` subtitles and fonts, returning full structured evidence.
pub(crate) fn verify_relay_stream(
    session: &ActivePlaybackSession,
    continuation: Option<PlaybackContinuation>,
    ca: Option<&Path>,
) -> Result<crate::video::Evidence, DesktopError> {
    let stream = session
        .resolved
        .primary_stream
        .as_option()
        .cloned()
        .ok_or_else(|| DesktopError::InvalidState("missing primary stream".into()))?;
    let external_subtitles = session.external_subtitle_urls();
    let font_urls = session.font_urls();
    let font_dir = if font_urls.is_empty() {
        None
    } else {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(crate::video::stage_relay_fonts(
            &session.server_origin,
            &font_urls,
            ca,
        ))?
    };
    run_compositor_probe(
        VideoSource::Stream {
            server_origin: session.server_origin.clone(),
            stream: Box::new(stream),
            start_seconds: None,
            external_subtitles,
            font_dir,
            continuation,
            alang: None,
        },
        ca,
    )
}
