#!/usr/bin/env bash
# Snapshot only tracked code. Include the complete locked Rust dependency tree,
# the native sources and all recipes for an offline build.
set -euo pipefail
root=$(realpath -m "${1:?expected an empty output directory}")
mkdir -p "$root"
mkdir "$root/source"
git ls-files -z | tar --null -T - -cf - | tar -xf - -C "$root/source"
git rev-parse HEAD >"$root/source/REVISION"
git show -s --format=%ct HEAD >"$root/source/SOURCE_DATE_EPOCH"
cd "$root/source"
mkdir .cargo
cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
bash packaging/fetch.sh archives
epoch=$(cat SOURCE_DATE_EPOCH)
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" \
    --format=gnu -cf - . | gzip -n > "$root/suyori-desktop-source.tar.gz"
