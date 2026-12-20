#!/usr/bin/env bash
# Exercise the actual exit trap against a private fake USB tree and command set.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
sandbox=$(mktemp -d)
trap 'rm -rf -- "$sandbox"' EXIT
mkdir -p "$sandbox"/{bin,devices/et5,usb/001,companion/target/debug}
# Substitute only the device paths and character-device predicate. The isolated
# PATH has neither real sudo nor a timeout command, and no real binary is copied.
sed -e 's|/sys/bus/usb/devices/|devices/|g' -e 's|/dev/bus/usb/|usb/|g' \
    -e 's/ -c \$/ -f $/g' probe.sh > "$sandbox/probe.sh"
cd -- "$sandbox"
for command in grep stat dirname; do ln -s "/usr/bin/$command" "bin/$command"; done
ln -s /usr/bin/true bin/cargo
echo 2104 > devices/et5/idVendor
echo 0313 > devices/et5/idProduct
echo 1 > devices/et5/busnum
echo 2 > devices/et5/devnum
cat > bin/getfacl <<'MOCK'
#!/bin/bash
echo 'user::rw-'
if [[ -e changed ]]; then echo 'user:123:rw-'; fi
if [[ -e granted ]]; then
    echo "user:$UID:rw-"
    echo 'group::rw-'
    echo 'mask::rw-'
else
    echo 'group::rw-'
fi
echo 'other::r--'
MOCK
cat > bin/sudo <<'MOCK'
#!/bin/bash
set -eu
if [[ $1 == -v ]]; then
    if [[ -e granted ]]; then
        echo revalidate >> events
        case "$scenario" in
            denied) exit 1 ;;
            interrupted_cleanup) kill -TERM "$PPID"; exit 1 ;;
            replaced) /usr/bin/mv usb/001/002 old-node; : > usb/001/002 ;;
            changed) : > changed ;;
        esac
    fi
    exit 0
fi
[[ $1 == -n && $2 == /usr/bin/setfacl && $5 == -- && $6 == usb/001/002 ]]
if [[ $3 == -m && $4 == "u:$UID:rw" ]]; then
    echo grant >> events
    : > granted
elif [[ $3 == -x && $4 == "u:$UID,m" && -e granted ]]; then
    echo revoke >> events
    if [[ $scenario != failed_restore ]]; then /usr/bin/unlink granted; fi
else
    exit 2
fi
MOCK
cat > companion/target/debug/et5-companion <<'MOCK'
#!/bin/bash
[[ $1 == --live-dp2 ]] || exit 2
echo run >> events
if [[ $scenario == app_error ]]; then exit 7; fi
if [[ $scenario == launcher_signal ]]; then
    trap 'echo display-restored >> events; exit 0' TERM
    kill -TERM "$PPID"
    /usr/bin/sleep 0.25
    exit 8
fi
MOCK
chmod 700 bin/sudo bin/getfacl companion/target/debug/et5-companion
for scenario in normal app_error denied replaced changed failed_restore preexisting interrupted_cleanup launcher_signal; do
    rm -f -- granted changed usb/001/002 old-node
    : > events
    : > usb/001/002
    if [[ $scenario != preexisting ]]; then chmod 400 usb/001/002; fi
    result=0
    env -i PATH="$sandbox/bin" scenario="$scenario" /bin/bash probe.sh --companion-dp2 > log 2>&1 || result=$?
    expected=$'grant\nrun\nrevalidate\nrevoke'
    case "$scenario" in
        normal) [[ $result == 0 ]]; grep -q 'Original USB permissions restored' log ;;
        app_error) [[ $result == 7 ]]; grep -q 'Original USB permissions restored' log ;;
        launcher_signal)
            [[ $result != 0 ]]
            expected=$'grant\nrun\ndisplay-restored\nrevalidate\nrevoke'
            grep -q 'Original USB permissions restored' log ;;
        preexisting) [[ $result == 0 ]]; expected=run ;;
        failed_restore) [[ $result == 1 ]]; grep -q 'reconnect' log ;;
        interrupted_cleanup)
            [[ $result == 1 ]]
            grep -q 'USB cleanup interrupted. Unplug and reconnect' log
            expected=$'grant\nrun\nrevalidate' ;;
        *) [[ $result == 1 ]]; grep -q 'reconnect' log; expected=$'grant\nrun\nrevalidate' ;;
    esac
    [[ $(<events) == "$expected" ]] || { cat events log >&2; exit 1; }
    echo "Companion launcher passed ($scenario)"
done
