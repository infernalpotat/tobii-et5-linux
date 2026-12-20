#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
cargo build --release --offline --locked
bash wine/build.sh
testhome=$(mktemp -d)
export HOME="$testhome" WINEPREFIX="$testhome/wine" WINEDLLOVERRIDES="mscoree,mshtml="
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
cleanup(){
    wineserver -k || true
    wineserver -w || true
    rm -rf -- "$testhome"
}
trap cleanup EXIT
timeout 40 wineboot -i
wineserver -w
timeout 15 wine target/et5-check.exe &
checker=$!
target/release/et5-lab simulate-sc | timeout 45 wine target/et5-adapter.exe &
adapter=$!
status=0
wait "$checker" || status=$?
echo "Wine test client exit status $status"
if (( status != 0 )); then exit "$status"; fi
wait "$adapter"
echo 'Wine discovery, registration, metadata, gaze, head motion, stop and disconnect passed.'
