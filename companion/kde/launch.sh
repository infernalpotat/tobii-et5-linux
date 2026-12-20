#!/bin/bash
# KDE uses the installed binary and existing desktop permissions only.
set -eu
fail(){
    echo "$1" >&2
    /usr/bin/kdialog --title "Tobii Tracking Studio" --error "$1" || true
    exit 1
}
# A launcher-only stop must reach the worker so the tracker is restored.
run_session(){
    local child= interrupted=0 status=0
    trap 'interrupted=1; if [[ -n $child ]]; then kill -TERM "$child" 2>/dev/null || true; fi' INT TERM HUP
    ./et5-companion "$@" &
    child=$!
    if (( interrupted )); then kill -TERM "$child" 2>/dev/null || true; fi
    wait "$child" || status=$?
    if (( interrupted )); then
        trap '' INT TERM HUP
        if (( status > 128 )); then
            status=0
            wait "$child" || status=$?
        fi
        if (( status == 0 )); then exit 130; fi
    fi
    trap - INT TERM HUP
    return "$status"
}
cd -- "$(dirname -- "$0")" || fail "Cannot find Tracking Studio. Reinstall the launcher."
[[ -x ./et5-companion ]] || fail "The companion executable is missing. Reinstall the launcher."
case "${1:-}" in
    --simulate)
        run_session || fail "The simulator closed unexpectedly. Check your graphics session and try again."
        ;;
    --live-dp2)
        nodes=()
        for device in /sys/bus/usb/devices/*; do
            [[ -r $device/idVendor && -r $device/idProduct ]] || continue
            [[ $(<"$device/idVendor") == 2104 && $(<"$device/idProduct") == 0313 ]] || continue
            printf -v node '/dev/bus/usb/%03d/%03d' "$(<"$device/busnum")" "$(<"$device/devnum")"
            nodes+=("$node")
        done
        (( ${#nodes[@]} == 1 )) || fail "Connect exactly one Tobii Eye Tracker 5, then reopen Tracking Studio. You can also right-click the launcher and choose Launch Simulator."
        node=${nodes[0]}
        [[ -c $node && -r $node && -w $node ]] || fail "Cannot access the eye tracker. Reconnect it and check the ET5 udev rule for your active desktop session."
        # Lock this installation's directory for the lifetime of a live launch.
        exec 9< .
        /usr/bin/flock -n 9 || fail "A live session is already open. Return to the existing Tracking Studio window."
        run_session --live-dp2 || fail "The live session failed. Close any other tracker apps. Unplug and reconnect the ET5 before trying again. Run bash probe.sh --check-display in the project folder to verify recovery."
        ;;
    *) fail "Invalid launch mode. Reinstall the Tracking Studio launcher." ;;
esac
