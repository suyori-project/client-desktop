#!/usr/bin/env bash
# Use a new compositor, socket and runtime directory, independent of any
# interactive graphical session. Mesa provides desktop GL even on CPU CI.
set -euo pipefail
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET DBUS_SESSION_BUS_ADDRESS
export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR=$(mktemp -d)
export LIBGL_ALWAYS_SOFTWARE=1
extra_flags=()
if weston --help 2>&1 | grep -q -- '--fake-seat'; then
    extra_flags+=(--fake-seat)
fi
weston --backend=headless-backend.so --shell=kiosk-shell.so --no-config \
  --idle-time=0 --socket=suyori-playback --width=960 --height=540 \
  "${extra_flags[@]}" \
  --log="$XDG_RUNTIME_DIR/weston.log" &
weston_pid=$!
# shellcheck disable=SC2329  # Invoked by the EXIT trap.
cleanup() {
    kill "$weston_pid" 2>/dev/null || true
    wait "$weston_pid" || true
    rm -rf -- "$XDG_RUNTIME_DIR"
}
trap 'cleanup' EXIT
export WAYLAND_DISPLAY=suyori-playback
for _ in {1..100}; do
    if [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
        timeout 90 "$@"
        exit 0
    fi
    sleep 0.1
done
cat "$XDG_RUNTIME_DIR/weston.log" >&2
exit 1
