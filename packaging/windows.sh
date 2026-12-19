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

# Supply only a software GL driver in the disposable test directory.
# The media library comes from the downloaded ZIP.
pwsh -NoProfile -File tests/media/windows.ps1 -SkipPlayer
cp target/debug/{opengl32,libgallium_wgl}.dll "$player/"
export PATH="$PWD/target/debug:$PATH" GALLIUM_DRIVER=llvmpipe LIBGL_ALWAYS_SOFTWARE=1
bash tests/media/make.sh target/probe.mkv "C:/Windows/Fonts/arial.ttf"
timeout 90 "$player/suyori-desktop.exe" --probe-compositor target/probe.mkv > target/proof.json
python packaging/verify.py windows "$player" target/proof.json
