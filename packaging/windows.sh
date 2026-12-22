#!/usr/bin/env bash
# Run from the extracted source bundle in Git Bash.
set -euo pipefail
runtime=${1:?expected audited Windows media directory}
output=${2:?expected output directory}
export SOURCE_DATE_EPOCH RUSTFLAGS
SOURCE_DATE_EPOCH=$(cat SOURCE_DATE_EPOCH)
RUSTFLAGS="-C link-arg=/Brepro --remap-path-prefix=$(pwd -W)=."
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --release --frozen
python packaging/package.py windows "$runtime" "$output"
archive=suyori-desktop-windows-x86_64.zip
(
    cd "$output/dist"
    sha256sum --check SHA256SUMS-windows
    python -m zipfile -e "$archive" ../unpacked
)
player="$output/unpacked/Suyori"
"$player/suyori-desktop.exe" --version
python packaging/package.py windows "$runtime" "$output/repeat"
cmp "$output/dist/$archive" "$output/repeat/dist/$archive"

# Only ffmpeg.exe is needed to generate the HEVC + ASS probe fixture.
# GPUI and the packaged libmpv-2.dll composite directly over Windows D3D11 (WARP on headless CI).
pwsh -NoProfile -File tests/media/windows.ps1 -SkipPlayer
export PATH="$PWD/target/debug:$PATH"
bash tests/media/make.sh target/probe.mkv "C:/Windows/Fonts/arial.ttf"
timeout 90 "$player/suyori-desktop.exe" --probe-compositor target/probe.mkv > target/proof.json
python packaging/verify.py windows "$player" target/proof.json
