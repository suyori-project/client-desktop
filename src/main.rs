//! Suyori native desktop entry point.
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::process::ExitCode;

use suyori_client_core::capabilities::desktop_libmpv;
use suyori_desktop::Settings;

const HELP: &str = "Suyori Desktop

  suyori-desktop [--server-url HTTPS_URL] [--client-id ID] [--ca-file PEM] [--queue-file PATH]
  suyori-desktop --capabilities
  suyori-desktop --probe-compositor FIXTURE.mkv
  suyori-desktop --version

Use --ca-file to trust a PEM bundle for the server and playback.
Use --queue-file to persist pending progress for one account.
Generate the verification fixture with tests/media/make.sh.";

enum Mode {
    Native(Settings),
    Capabilities(String),
    Verify(PathBuf),
    Version,
    Help,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Mode, &'static str> {
    let mut settings = Settings {
        server_url: String::new(),
        client_id: "suyori-desktop".to_owned(),
        ca_file: None,
        queue_file: None,
        oidc_loopback_port: None,
    };
    let args: Vec<_> = args.into_iter().collect();
    if let [flag] = args.as_slice() {
        match flag.as_str() {
            "--version" | "-V" => return Ok(Mode::Version),
            "--help" | "-h" => return Ok(Mode::Help),
            _ => {}
        }
    }
    let mut iter = args.into_iter();
    let mut fixture = None;
    let mut export = false;
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))
                .ok_or("Missing option value")
        };
        match arg.as_str() {
            "--server-url" => settings.server_url = value()?,
            "--client-id" => settings.client_id = value()?,
            "--queue-file" => settings.queue_file = Some(value()?.into()),
            "--ca-file" => settings.ca_file = Some(value()?.into()),
            "--capabilities" => export = true,
            "--probe-compositor" => fixture = Some(PathBuf::from(value()?)),
            _ => return Err("Unknown option"),
        }
    }
    match (fixture, export) {
        (Some(_), true) => Err("Select one diagnostic mode"),
        (Some(path), false) => Ok(Mode::Verify(path)),
        (None, true) => Ok(Mode::Capabilities(settings.client_id)),
        _ => Ok(Mode::Native(settings)),
    }
}

fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let verify = args.iter().any(|s| s == "--probe-compositor");
    let result = match parse(args) {
        Ok(Mode::Native(settings)) => suyori_desktop::run(settings).map_err(|err| err.to_string()),
        Ok(Mode::Capabilities(client)) => {
            println!("{}", serde_json::json!(desktop_libmpv(client)));
            Ok(())
        }
        Ok(Mode::Verify(path)) => suyori_desktop::verify_compositor(&path)
            .map(|output| println!("{output}"))
            .map_err(|err| err.to_string()),
        Ok(Mode::Version) => {
            println!(
                "{} {} {}-{}",
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            Ok(())
        }
        Ok(Mode::Help) => {
            println!("{HELP}");
            Ok(())
        }
        Err(message) => Err(format!("{message}. Use --help for usage.")),
    };
    if let Err(message) = result {
        if verify {
            println!(
                "{}",
                serde_json::json!({"seamless_scene_graph_verified": false})
            );
        }
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_an_exclusive_command() {
        assert!(matches!(parse(["--version".into()]), Ok(Mode::Version)));
        for flag in ["--version", "-V", "--help", "-h"] {
            assert!(parse([flag.into(), "--probe-compositor".into(), "film.mkv".into()]).is_err());
            assert!(parse(["--probe-compositor".into(), "film.mkv".into(), flag.into()]).is_err());
        }
    }

    #[test]
    fn verification_is_never_an_implicit_success() {
        assert!(parse(["--probe-compositor".into()]).is_err());
        assert!(parse(["--probe-compositor".into(), "--capabilities".into()]).is_err());
        assert!(
            parse([
                "--probe-compositor".into(),
                "test.mkv".into(),
                "--capabilities".into()
            ])
            .is_err()
        );
    }
}
