#!/usr/bin/env bash
# Run from a clean source bundle with a vendored Cargo tree.
set -euo pipefail
output=$(realpath -m "${1:?expected output directory}")
export SOURCE_DATE_EPOCH
SOURCE_DATE_EPOCH=$(cat SOURCE_DATE_EPOCH)
export RUSTFLAGS="--remap-path-prefix=$PWD=." CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --frozen --release
python3 packaging/package.py linux "$output/linux/runtime" "$output/linux"
app=suyori-desktop-linux-x86_64.AppImage
(
    cd "$output/linux/dist"
    sha256sum --check SHA256SUMS-linux
    "./$app" --appimage-extract-and-run --version
    cd ..
    "dist/$app" --appimage-extract > /dev/null
)
bash tests/media/make.sh "$output/probe.mkv"
SUYORI_WAYLAND_COMPOSITOR=labwc bash tests/media/wayland.sh "$output/linux/dist/$app" \
    --appimage-extract-and-run --probe-compositor "$output/probe.mkv" > "$output/proof.json"
python3 packaging/verify.py linux "$output/linux/squashfs-root" "$output/proof.json"

# Re-assemble from the same audited binaries and compare every byte.
python3 packaging/package.py linux "$output/linux/runtime" "$output/repeat"
cmp "$output/linux/dist/$app" "$output/repeat/dist/$app"
