#!/usr/bin/env bash
# Keep the driver unprivileged even without a udev rule.
set -euo pipefail
cd -- "$(dirname -- "$0")"
if (( $# == 0 )); then
    mode=probe
elif [[ $# == 1 && $1 == --check-display ]]; then
    mode=check-display
    echo 'Checking the ET5 display area without gaze streaming or display changes.'
elif [[ $# == 1 && $1 == --temporary-dp2 ]]; then
    mode=probe-dp2
    echo 'Temporary DP-2 geometry test. Leave the ET5 connected until display and USB cleanup finish.'
elif [[ $# == 1 && $1 == --companion-dp2 ]]; then
    mode=companion
    echo 'Live DP-2 preview until you exit. Keep this terminal open and the tracker connected through cleanup.'
else
    echo 'Usage: bash probe.sh [--check-display | --temporary-dp2 | --companion-dp2]' >&2
    exit 2
fi
if (( EUID == 0 )); then echo 'Run this as your normal desktop user.' >&2; exit 1; fi
if [[ $mode == companion ]]; then
    cargo build --manifest-path companion/Cargo.toml --locked --offline
else
    cargo build --offline --locked --release
fi
nodes=()
for d in /sys/bus/usb/devices/*; do
    [[ -r $d/idVendor && -r $d/idProduct ]] || continue
    [[ $(<"$d/idVendor") == 2104 && $(<"$d/idProduct") == 0313 ]] || continue
    printf -v node '/dev/bus/usb/%03d/%03d' "$(<"$d/busnum")" "$(<"$d/devnum")"
    nodes+=("$node")
done
if (( ${#nodes[@]} != 1 )) || [[ ! -c ${nodes[0]} ]]; then
    echo 'Connect exactly one Eye Tracker 5 and run on the host desktop.' >&2
    exit 1
fi
node=${nodes[0]}
if [[ ! -r $node || ! -w $node ]]; then
    before=$(getfacl -cpn -- "$node")
    if grep -Eq '^(user:[0-9]|group:[0-9]|mask:)' <<<"$before"; then
        echo 'Existing custom USB permissions detected. Leaving them unchanged.' >&2
        exit 1
    fi
    if [[ $before != $'user::rw-\ngroup::rw-\nother::r--' ]]; then
        echo 'USB mode differs from the reviewed baseline. No change made.' >&2
        exit 1
    fi
    printf -v expected 'user::rw-\nuser:%s:rw-\ngroup::rw-\nmask::rw-\nother::r--' "$UID"
    identity=$(stat -c '%d:%i:%t:%T' "$node")
    same_device() { [[ -c $node && $(stat -c '%d:%i:%t:%T' "$node") == "$identity" ]]; }
    cleanup(){
        trap 'echo "USB cleanup interrupted. Unplug and reconnect the ET5." >&2; exit 1' INT TERM HUP
        if [[ ! -e $node ]]; then
            echo 'Original USB node disconnected.' >&2
            return
        fi
        local current
        if ! same_device || ! current=$(getfacl -cpn -- "$node"); then
            echo 'Device identity or permissions could not be verified. Reconnect the ET5.' >&2
            exit 1
        fi
        if [[ $current == "$before" ]]; then return; fi
        if [[ $current != "$expected" ]]; then
            echo 'USB permissions changed independently. Unplug and reconnect the ET5.' >&2
            exit 1
        fi
        # A long live run can outlast sudo's credential cache. Never keep it
        # alive in the background. Check the node again after any prompt.
        if [[ $mode == companion ]] &&
           ! sudo -v -p '[sudo] Remove temporary ET5 access. Password for %p: '; then
            echo 'USB cleanup could not be authorised. Unplug and reconnect the ET5.' >&2
            exit 1
        fi
        if ! same_device || [[ $(getfacl -cpn -- "$node") != "$expected" ]] ||
           ! sudo -n /usr/bin/setfacl -x "u:$UID,m" -- "$node" ||
           ! same_device ||
           [[ $(getfacl -cpn -- "$node") != "$before" ]]; then
            echo 'Could not safely restore USB permissions. Unplug and reconnect the ET5.' >&2
            exit 1
        fi
        echo 'Original USB permissions restored.'
    }
    echo "Temporary read/write access for this account on $node only. Unplug the tracker if interrupted."
    if [[ $mode == companion ]]; then
        echo 'On exit, check this terminal. Sudo may ask again to remove USB access.'
    fi
    sudo -v
    same_device && [[ $(getfacl -cpn -- "$node") == "$before" ]] || exit 1
    trap cleanup EXIT
    trap 'exit 130' INT TERM HUP
    sudo -n /usr/bin/setfacl -m "u:$UID:rw" -- "$node"
fi
if [[ $mode == companion ]]; then
    # Bash defers signal traps for a foreground command. An interruptible wait
    # lets the launcher request shutdown and wait for display restoration first.
    child=
    interrupted=0
    stop_companion(){
        interrupted=1
        if [[ -n $child ]]; then
            kill -TERM "$child" 2>/dev/null || true
        fi
    }
    trap stop_companion INT TERM HUP
    companion/target/debug/et5-companion --live-dp2 &
    child=$!
    if (( interrupted )); then stop_companion; fi
    status=0
    wait "$child" || status=$?
    if (( interrupted )); then
        # The signal may have interrupted wait itself. Reap before the EXIT trap.
        trap '' INT TERM HUP
        if (( status > 128 )); then
            status=0
            wait "$child" || status=$?
        fi
        if (( status == 0 )); then exit 130; fi
    fi
    child=
    if (( status != 0 )); then
        echo 'Live session failed. If restoration is uncertain, reconnect the ET5 and run bash probe.sh --check-display.' >&2
        exit "$status"
    fi
else
    target/release/et5-lab "$mode"
fi
