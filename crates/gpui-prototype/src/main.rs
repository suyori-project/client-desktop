//! CLI entry point for the GPUI + `libmpv` zero-copy GPU composition prototype.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "Suyori GPUI + libmpv Zero-Copy Prototype

  suyori-gpui-prototype --probe-compositor FIXTURE.mkv
  suyori-gpui-prototype --play FIXTURE.mkv
  suyori-gpui-prototype --version

Generate the HEVC Main 10 + styled ASS fixture with tests/media/make.sh.";

enum Mode {
    Probe(PathBuf),
    Play(PathBuf),
    Version,
    Help,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Mode, &'static str> {
    let args: Vec<_> = args.into_iter().collect();
    match args.as_slice() {
        [flag] if matches!(flag.as_str(), "--version" | "-V") => Ok(Mode::Version),
        [flag] if matches!(flag.as_str(), "--help" | "-h") => Ok(Mode::Help),
        [flag, path]
            if flag == "--probe-compositor" && !path.is_empty() && !path.starts_with("--") =>
        {
            Ok(Mode::Probe(PathBuf::from(path)))
        }
        [flag, path] if flag == "--play" && !path.is_empty() && !path.starts_with("--") => {
            Ok(Mode::Play(PathBuf::from(path)))
        }
        _ => Err("Invalid arguments"),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let is_probe = args.iter().any(|arg| arg == "--probe-compositor");
    let result = match parse(args) {
        Ok(Mode::Probe(path)) => suyori_gpui_prototype::verify_compositor(path)
            .map(|json| println!("{json}"))
            .map_err(|err| err.to_string()),
        Ok(Mode::Play(path)) => {
            suyori_gpui_prototype::run_player(path).map_err(|err| err.to_string())
        }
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
        if is_probe {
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
    fn parses_valid_cli_modes() {
        assert!(matches!(parse(["--version".into()]), Ok(Mode::Version)));
        assert!(matches!(parse(["--help".into()]), Ok(Mode::Help)));
        assert!(matches!(
            parse(["--probe-compositor".into(), "probe.mkv".into()]),
            Ok(Mode::Probe(_))
        ));
        assert!(matches!(
            parse(["--play".into(), "probe.mkv".into()]),
            Ok(Mode::Play(_))
        ));
    }

    #[test]
    fn rejects_incomplete_or_mixed_arguments() {
        assert!(parse(["--probe-compositor".into()]).is_err());
        assert!(parse(["--play".into()]).is_err());
        assert!(
            parse([
                "--probe-compositor".into(),
                "a.mkv".into(),
                "--version".into()
            ])
            .is_err()
        );
    }
}
