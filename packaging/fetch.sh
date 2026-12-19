#!/usr/bin/env bash
# No credentials are used. Verify already downloaded files as well as new ones.
set -euo pipefail
dir=${1:?pass the destination directory}
mkdir -p "$dir"
while read -r digest name url; do
    if [[ ! -f "$dir/$name" ]]; then
        curl --proto '=https' --proto-redir '=https' --retry 3 --fail --location \
            --silent --show-error "$url" -o "$dir/$name.partial"
        printf '%s  %s\n' "$digest" "$dir/$name.partial" | sha256sum --check
        mv "$dir/$name.partial" "$dir/$name"
    fi
    printf '%s  %s\n' "$digest" "$dir/$name" | sha256sum --check
done < "$(dirname "$0")/sources.lock"
