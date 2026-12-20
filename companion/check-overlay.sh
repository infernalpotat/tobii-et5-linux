#!/usr/bin/env bash
# Synthetic protocol test for the local x86-64 Linux development environment.
set -euo pipefail
cd -- "$(dirname -- "$0")"
if (( $# == 0 )); then
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER='bash check-overlay.sh'
    exec cargo test --offline --locked overlay_
fi

# Cargo invokes this file again with the compiled test executable and filter.
sandbox=$(mktemp -d)
trap 'rm -rf -- "$sandbox"' EXIT
export HOME="$sandbox" XDG_RUNTIME_DIR="$sandbox" XDG_CONFIG_HOME="$sandbox/config"
export XDG_CACHE_HOME="$sandbox/cache" XDG_DATA_HOME="$sandbox/data" XDG_STATE_HOME="$sandbox/state"
unset WAYLAND_SOCKET DISPLAY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS KDE_FULL_SESSION
export WAYLAND_DISPLAY=et5-test ET5_VIRTUAL_KWIN=1
dbus-run-session -- bash -eu -c '
    kwin_wayland --virtual --width 2560 --height 1440 --no-global-shortcuts --no-kactivities --socket et5-test &
    compositor=$!
    trap "kill $compositor || true; wait $compositor || true" EXIT
    for i in {1..100}; do
        test -S "$HOME/et5-test" && break
        sleep 0.05
    done
    test -S "$HOME/et5-test"
    timeout 15 "$@"
' bash "$@"
