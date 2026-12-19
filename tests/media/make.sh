#!/usr/bin/env bash
# Produce media at test time so no external streams or binaries are required.
set -euo pipefail
out=${1:?expected test media path}
here=$(dirname "$0")
font=${2:-$(fc-match -f '%{file}' 'DejaVu Sans')}
test -r "$font"
ffmpeg -nostdin -loglevel error -y -f lavfi -i testsrc2=duration=12:size=640x360:rate=24 \
    -i "$here/probe.ass" -map 0:v -map 1:s -vf hue=s=0 -c:v libx265 -preset ultrafast \
    -x265-params pools=2:log-level=error -pix_fmt yuv420p10le -g 24 -c:s copy \
    -metadata:s:s:0 language=eng -disposition:s:0 0 -attach "$font" \
    -metadata:s:t:0 mimetype=font/ttf -metadata:s:t:0 filename="$(basename "$font")" "$out"
test -s "$out"
