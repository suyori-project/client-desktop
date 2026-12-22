#!/usr/bin/env bash
# Use a new compositor, socket and runtime directory, independent of any
# interactive graphical session. Mesa provides desktop GL even on CPU CI.
set -euo pipefail
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET DBUS_SESSION_BUS_ADDRESS
export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR=$(mktemp -d)
export LIBGL_ALWAYS_SOFTWARE=1

use_labwc=0
if [[ ${SUYORI_WAYLAND_COMPOSITOR:-} == labwc ]]; then
    use_labwc=1
fi

compositor_log="$XDG_RUNTIME_DIR/compositor.log"
if [[ $use_labwc -eq 1 ]]; then
    mkdir -p "$XDG_RUNTIME_DIR/labwc-cfg"
    WLR_BACKENDS=headless \
    WLR_LIBINPUT_NO_DEVICES=1 \
    WLR_RENDERER=pixman \
    LIBSEAT_BACKEND=noop \
        labwc -C "$XDG_RUNTIME_DIR/labwc-cfg" >"$compositor_log" 2>&1 &
    compositor_pid=$!
else
    extra_flags=()
    if weston --help 2>&1 | grep -q -- '--fake-seat'; then
        extra_flags+=(--fake-seat)
    fi
    weston --backend=headless-backend.so --shell=kiosk-shell.so --no-config \
      --idle-time=0 --socket=suyori-playback --width=960 --height=540 \
      "${extra_flags[@]}" \
      --log="$compositor_log" &
    compositor_pid=$!
fi

# shellcheck disable=SC2329  # Invoked by the EXIT trap.
cleanup() {
    kill "$compositor_pid" 2>/dev/null || true
    wait "$compositor_pid" || true
    rm -rf -- "$XDG_RUNTIME_DIR"
}
trap 'cleanup' EXIT

for _ in {1..100}; do
    if [[ $use_labwc -eq 1 ]]; then
        for sock in "$XDG_RUNTIME_DIR"/wayland-*; do
            if [[ -S $sock ]]; then
                export WAYLAND_DISPLAY
                WAYLAND_DISPLAY=$(basename "$sock")
                timeout 90 "$@"
                exit 0
            fi
        done
    else
        export WAYLAND_DISPLAY=suyori-playback
        if [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
            timeout 90 "$@"
            exit 0
        fi
    fi
    sleep 0.1
done
cat "$compositor_log" >&2
exit 1
