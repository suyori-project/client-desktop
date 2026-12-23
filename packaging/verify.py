"""Verify the actual extracted files, executable and native playback evidence."""

import json
import math
import subprocess
import sys
import tomllib
from pathlib import Path

from audit import sha256


def verify(platform, directory, proof):
    if platform not in {"linux", "windows"}:
        raise ValueError("Unsupported platform")
    windows = platform == "windows"
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    target = platform + "-x86_64"
    executable = "suyori-desktop" + (".exe" if windows else "")
    library = "libmpv-2.dll" if windows else "libmpv.so.2"
    build = json.loads((directory / "build.json").read_text())
    media = json.loads((directory / "media-audit.json").read_text())
    if (
        build["version"] != version
        or build["target"] != target
        or build["revision"] != Path("REVISION").read_text().strip()
        or build["binary"] != executable
        or media["library"] != library
        or sha256(directory / executable) != build["sha256"]
        or sha256(directory / library) != media["sha256"]
        or sha256(directory / "sources.lock") != sha256(Path("packaging/sources.lock"))
    ):
        raise ValueError("The package does not match its binary or source metadata")
    for name in (
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "licenses/rust.txt",
        "licenses/media/mpv/Copyright",
        "licenses/media/libass/COPYING",
        "licenses/media/ffmpeg/COPYING.LGPLv2.1",
    ):
        if not (directory / name).stat().st_size:
            raise ValueError(f"Missing notice {name}")
    reported = subprocess.check_output(
        [(directory / executable).resolve(), "--version"], text=True
    )
    if reported.strip() != f"suyori-desktop {version} {target}":
        raise ValueError("Packaged executable returned an unexpected version")
    result = json.loads(proof.read_text(encoding="utf-8-sig"))
    playback = result["playback"]
    if (
        result.get("seamless_scene_graph_verified") is not True
        or playback["backend"] != ("windows" if windows else "wayland")
        or (windows and playback.get("zero_copy_transport") != "windows-d3d11-shared-device")
        or playback.get("cpu_readbacks_in_render_path") != 0
        or playback.get("child_windows") != 0
        or playback.get("video_resizes", 0) < 1
        or playback["mpv_version"] != "mpv v" + media["builds"]["mpv"]["version"]
        or playback["ffmpeg_version"] != media["builds"]["ffmpeg"]["version"]
        or playback["moving_pixels"] <= 120
        or playback.get("overlay_alpha_blended_moving_pixels", 0) <= 40
        or playback["styled_subtitle_pixels"] <= 80
        or not math.isclose(playback["after_seek"], 9, abs_tol=0.25)
        or playback["position_seconds"] <= playback["after_seek"]
    ):
        raise ValueError("Packaged player failed media verification")
    print(reported.strip(), json.dumps(playback, sort_keys=True))


if __name__ == "__main__":
    verify(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
