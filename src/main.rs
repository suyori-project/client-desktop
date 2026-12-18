//! `suyori-desktop` native desktop client executable.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::process::ExitCode;

use serde::Serialize;
use suyori_client_core::client::SuyoriClient;
use suyori_client_core::offline_queue::OfflineWatchStatus;
use suyori_desktop::DesktopError;
use suyori_desktop::app::{DesktopAppController, DeviceLoginPollOutcome};
use suyori_desktop::video::compositor::{
    CompositorProbeReport, RenderSurfaceCompositor, SceneGraphCompositor, probe_compositor_target,
};
use suyori_desktop::video::mpv_render::{
    MpvProbeReport, MpvRenderAdapter, MpvRenderConfig, probe_libmpv_runtime,
};
use time::OffsetDateTime;
use tokio::io::{AsyncBufReadExt, BufReader};

const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8080";
const DEFAULT_CLIENT_ID: &str = "suyori-desktop";

#[derive(Debug, Clone)]
struct CliOptions {
    server_url: String,
    client_id: String,
    probe_compositor: bool,
    queue_file: Option<PathBuf>,
    show_help: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_SERVER_URL.to_owned(),
            client_id: DEFAULT_CLIENT_ID.to_owned(),
            probe_compositor: false,
            queue_file: None,
            show_help: false,
        }
    }
}

#[derive(Debug, Serialize)]
struct CombinedProbeOutput {
    compositor: CompositorProbeReport,
    libmpv: MpvProbeReport,
    seamless_scene_graph_verified: bool,
    child_window_embedding: bool,
    verification_error: Option<String>,
    configured_mpv_options: Vec<(String, String)>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<CliOptions, String> {
    let mut opts = CliOptions::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--server-url" => {
                opts.server_url = iter
                    .next()
                    .ok_or_else(|| "--server-url requires a value".to_owned())?;
            }
            "--client-id" => {
                opts.client_id = iter
                    .next()
                    .ok_or_else(|| "--client-id requires a value".to_owned())?;
            }
            "--queue-file" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--queue-file requires a path".to_owned())?;
                opts.queue_file = Some(PathBuf::from(raw));
            }
            "--probe-compositor" => {
                opts.probe_compositor = true;
            }
            "-h" | "--help" => {
                opts.show_help = true;
            }
            other => {
                return Err(format!("unrecognized argument `{other}`"));
            }
        }
    }
    Ok(opts)
}

fn print_usage() {
    println!(
        "suyori-desktop — Suyori Native Desktop Client (GPL-3.0-or-later)\n\
         \n\
         USAGE:\n\
           suyori-desktop [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --server-url <URL>    Suyori Public API endpoint (default: {DEFAULT_SERVER_URL})\n\
           --client-id <ID>      Client identifier for capability negotiation (default: {DEFAULT_CLIENT_ID})\n\
           --queue-file <PATH>   Optional JSON file for persisting the offline progress queue\n\
           --probe-compositor    Verify Wayland/Windows scene-graph compositor & libmpv availability\n\
           -h, --help            Show this help message"
    );
}

fn run_compositor_probe() -> Result<(), DesktopError> {
    let compositor_report = probe_compositor_target();
    let mpv_report = probe_libmpv_runtime();
    let mpv_config = MpvRenderConfig::default();
    let configured_mpv_options = mpv_config.to_option_pairs()?;

    let reason = if !mpv_report.native_available {
        "native libmpv shared library not found; refusing to report simulated fallback as verified"
    } else {
        "real Wayland/Windows GPU scene-graph compositor and attached libmpv render context are not yet implemented"
    };

    let output = CombinedProbeOutput {
        compositor: compositor_report,
        libmpv: mpv_report,
        seamless_scene_graph_verified: false,
        child_window_embedding: false,
        verification_error: Some(reason.to_owned()),
        configured_mpv_options,
    };
    let json = serde_json::to_string_pretty(&output)
        .map_err(|err| DesktopError::Compositor(err.to_string()))?;
    println!("{json}");
    Err(DesktopError::Compositor(reason.to_owned()))
}

async fn run_interactive_loop(opts: CliOptions) -> Result<(), DesktopError> {
    let client = SuyoriClient::connect_plaintext(&opts.server_url)?;
    let mpv = MpvRenderAdapter::try_load_or_fallback(MpvRenderConfig::default())?;
    let compositor = SceneGraphCompositor::from_host_probe();
    let mut controller = DesktopAppController::new(opts.client_id, client, mpv, compositor);

    if let Some(ref queue_path) = opts.queue_file
        && queue_path.exists()
    {
        let restored = controller.load_offline_queue(queue_path)?;
        println!("Restored {restored} pending offline mutation(s).");
    }

    println!(
        "Suyori Desktop connected to {} (compositor={}, libmpv={:?})",
        opts.server_url,
        controller.compositor().target().backend_name(),
        controller.mpv().runtime_mode()
    );
    println!("Type `help` for commands or `quit` to exit.");

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        match tokens.as_slice() {
            ["quit"] | ["exit"] => break,
            ["help"] => {
                println!(
                    "Commands:\n\
                       probe                                    Print compositor & libmpv diagnostics\n\
                       providers                                List AuthService identity providers\n\
                       device-login <plugin_id>                 Begin RFC 8628 Device Code login\n\
                       device-poll <plugin_id> <device_code>    Poll Device Code sign-in\n\
                       profiles                                 Load profiles & select default\n\
                       shelves [placement]                      Load shelves (home|anime_home|shows_home|movies_home)\n\
                       status <media_id> <watch_status>         Update 6-status library state\n\
                       play <media_id> [episode_id]             Resolve & start seamless libmpv playback\n\
                       skip                                     Skip active intro/outro segment\n\
                       flush                                    Flush offline progress queue\n\
                       quit                                     Exit"
                );
            }
            ["probe"] => {
                if let Err(err) = run_compositor_probe() {
                    eprintln!("probe error: {err}");
                }
            }
            ["providers"] => match controller.list_auth_providers().await {
                Ok(list) => {
                    for p in list {
                        println!(
                            "- {} ({}) pkce={} device_flow={}",
                            p.plugin_id,
                            p.display_name,
                            p.supports_oidc_pkce,
                            p.supports_device_flow
                        );
                    }
                }
                Err(err) => eprintln!("error: {err}"),
            },
            ["device-login", plugin_id] => match controller.begin_device_login(*plugin_id).await {
                Ok(resp) => {
                    println!(
                        "Open {} and enter code {} (device_code={})",
                        resp.verification_uri, resp.user_code, resp.device_code
                    );
                }
                Err(err) => eprintln!("error: {err}"),
            },
            ["device-poll", plugin_id, device_code] => {
                match controller.poll_device_login(*plugin_id, *device_code).await {
                    Ok(DeviceLoginPollOutcome::Pending) => {
                        println!("Authorization pending...");
                    }
                    Ok(DeviceLoginPollOutcome::Authenticated { user }) => {
                        println!("Signed in as {} ({}).", user.display_name, user.username);
                    }
                    Err(err) => eprintln!("error: {err}"),
                }
            }
            ["profiles"] => match controller.load_profiles().await {
                Ok(profiles) => {
                    for p in profiles {
                        println!("- {} ({}) default={}", p.profile_id, p.name, p.is_default);
                    }
                }
                Err(err) => eprintln!("error: {err}"),
            },
            ["shelves"] => {
                print_shelves(&controller, "home").await;
            }
            ["shelves", placement] => {
                print_shelves(&controller, placement).await;
            }
            ["status", media_id, status_str] => match parse_watch_status(status_str) {
                Some(status) => {
                    let now = OffsetDateTime::now_utc();
                    match controller
                        .update_library_status(*media_id, status, None, None, None, now)
                        .await
                    {
                        Ok(outcome) => println!("library update: {outcome:?}"),
                        Err(err) => eprintln!("error: {err}"),
                    }
                }
                None => {
                    eprintln!(
                        "unknown status `{status_str}`; use watching|rewatching|paused|completed|plan_to_watch|dropped"
                    );
                }
            },
            ["play", media_id] => {
                start_playback_command(&mut controller, media_id, None).await;
            }
            ["play", media_id, episode_id] => {
                start_playback_command(&mut controller, media_id, Some((*episode_id).to_owned()))
                    .await;
            }
            ["skip"] => match controller.trigger_active_skip_segment() {
                Ok(Some(skip)) => {
                    println!(
                        "Triggered `{}` -> seeked to {:.1}s",
                        skip.label, skip.end_seconds
                    );
                }
                Ok(None) => println!("No active skip segment at current playback position."),
                Err(err) => eprintln!("error: {err}"),
            },
            ["flush"] => {
                let report = controller
                    .flush_offline_queue(OffsetDateTime::now_utc())
                    .await;
                println!(
                    "Flushed offline queue: ack={} retried={} dropped={}",
                    report.acknowledged, report.retried, report.dropped
                );
            }
            _ => {
                eprintln!("unknown command `{trimmed}`; type `help`");
            }
        }
    }

    if let Some(ref queue_path) = opts.queue_file {
        controller.save_offline_queue(queue_path)?;
    }
    Ok(())
}

async fn print_shelves(
    controller: &DesktopAppController<suyori_contracts::connectrpc::client::HttpClient>,
    placement: &str,
) {
    match controller.load_shelves(placement, 20).await {
        Ok(shelves) => {
            for shelf in shelves {
                println!(
                    "- [{}] {} ({} items, degraded={})",
                    shelf.shelf_id,
                    shelf.title,
                    shelf.items.len(),
                    shelf.degraded
                );
            }
        }
        Err(err) => eprintln!("error: {err}"),
    }
}

async fn start_playback_command(
    controller: &mut DesktopAppController<suyori_contracts::connectrpc::client::HttpClient>,
    media_id: &str,
    episode_id: Option<String>,
) {
    match controller.start_playback(media_id, episode_id).await {
        Ok(frame) => {
            println!(
                "Composited frame #{} ({}x{}, backend={}, child_window={})",
                frame.sequence, frame.width, frame.height, frame.backend, frame.uses_child_window
            );
        }
        Err(err) => eprintln!("error: {err}"),
    }
}

fn parse_watch_status(raw: &str) -> Option<OfflineWatchStatus> {
    match raw {
        "watching" => Some(OfflineWatchStatus::Watching),
        "rewatching" => Some(OfflineWatchStatus::Rewatching),
        "paused" => Some(OfflineWatchStatus::Paused),
        "completed" => Some(OfflineWatchStatus::Completed),
        "plan_to_watch" => Some(OfflineWatchStatus::PlanToWatch),
        "dropped" => Some(OfflineWatchStatus::Dropped),
        _ => None,
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("argument error: {msg}");
            print_usage();
            return ExitCode::FAILURE;
        }
    };

    if opts.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let result = if opts.probe_compositor {
        run_compositor_probe()
    } else {
        run_interactive_loop(opts).await
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("suyori-desktop error: {err}");
            ExitCode::FAILURE
        }
    }
}
