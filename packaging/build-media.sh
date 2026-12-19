#!/usr/bin/env bash
# Run from the extracted source bundle. Only the build tool image needs network.
set -euo pipefail
output=$(realpath -m "${1:?expected output directory}")
engine=${CONTAINER_ENGINE:-docker}
tag=${BUILDER_TAG:-suyori-desktop-media-builder}
userns=()
if [[ $engine == podman ]]; then
    userns=(--userns=keep-id)
fi
"$engine" build --tag "$tag" --file packaging/Containerfile packaging
for platform in linux windows; do
    mkdir -p "$output/$platform"
    # The inner shell receives the selected platform as $1.
    # shellcheck disable=SC2016
    "$engine" run --rm --network none "${userns[@]}" --user "$(id -u):$(id -g)" \
        -e SOURCE_DATE_EPOCH="$(cat SOURCE_DATE_EPOCH)" \
        -e HOME=/work -e JOBS="${JOBS:-4}" \
        -v "$PWD/packaging:/scripts:ro" -v "$PWD/archives:/sources:ro" \
        -v "$output/$platform:/work" "$tag" bash -ec '
            bash /scripts/media.sh "$1" /sources /work/build
            python3 /scripts/audit.py "$1" /work/build /work/runtime
        ' build "$platform"
done
