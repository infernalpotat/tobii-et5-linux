#!/bin/bash
# Test installation, argument routing and errors without a desktop or a real USB device.
set -euo pipefail
cd -- "$(dirname -- "$0")"
sandbox=$(mktemp -d)
trap 'rm -rf -- "$sandbox"' EXIT
mkdir -p "$sandbox"/{bin,target/release}
cp -r kde install-kde.sh "$sandbox/"
cd -- "$sandbox"
export PATH="$sandbox/bin:$PATH" XDG_DATA_HOME="$sandbox/Local apps é"
for tool in cargo kbuildsycoca6; do ln -s /usr/bin/true "bin/$tool"; done
# Redirect USB enumeration, dialogs and the binary into this private fixture.
sed -i -e 's|/sys/bus/usb/devices/|devices/|g' -e 's|/dev/bus/usb/|usb/|g' \
       -e 's|/usr/bin/kdialog|./dialog|g' -e 's/ -c \$/ -f $/g' kde/launch.sh
cat > target/release/et5-companion <<'APP'
#!/bin/bash
echo "args=$# $*" > invoked
if [[ ${signal_test:-} == yes ]]; then
    trap 'echo stopped > shutdown; exit 0' TERM
    kill -TERM "$PPID"
    /usr/bin/sleep 0.3
    exit 8
fi
exit "${mock_exit:-0}"
APP
id=local.et5.TrackingStudio
entry="$XDG_DATA_HOME/applications/$id.desktop"
app="$XDG_DATA_HOME/$id"
bash install-kde.sh
bash install-kde.sh
desktop-file-validate "$entry"
grep -Fx "Exec=\"$app/launch.sh\" --live-dp2" "$entry"
grep -Fx "Exec=\"$app/launch.sh\" --simulate" "$entry"
grep -Fx 'Actions=Simulator;' "$entry"
grep -Fx 'Terminal=false' "$entry"
cmp "kde/$id.svg" "$XDG_DATA_HOME/icons/hicolor/scalable/apps/$id.svg"
cat > "$app/dialog" <<'DIALOG'
#!/bin/bash
[[ $1 == --title && $2 == 'Tobii Tracking Studio' && $3 == --error ]] || exit 2
echo "$4" > message
DIALOG
chmod 700 "$app/dialog"
expect_error(){
    rm -f -- "$app/message"
    if "$app/launch.sh" "$1" 2>/dev/null; then exit 1; fi
    grep -Fq "$2" "$app/message"
}
expect_error --live-dp2 'Connect exactly one'
[[ ! -e $app/invoked ]]
"$app/launch.sh" --simulate
grep -Fx 'args=0 ' "$app/invoked"
mkdir -p "$app"/{devices/et5,usb/001}
echo 2104 > "$app/devices/et5/idVendor"
echo 0313 > "$app/devices/et5/idProduct"
echo 1 > "$app/devices/et5/busnum"
echo 2 > "$app/devices/et5/devnum"
expect_error --live-dp2 'Cannot access'
: > "$app/usb/001/002"
"$app/launch.sh" --live-dp2
grep -Fx 'args=1 --live-dp2' "$app/invoked"
mock_exit=7 expect_error --live-dp2 'verify recovery'
grep -Fq 'Unplug and reconnect' "$app/message"
rm -f -- "$app/message"
signal_test=yes "$app/launch.sh" --live-dp2 || status=$?
[[ ${status:-0} == 130 && -f $app/shutdown && ! -f $app/message ]]
mock_exit=7 expect_error --simulate 'simulator closed'
( flock -n 8; expect_error --live-dp2 'already open' ) 8< "$app"
cp -r "$app/devices/et5" "$app/devices/second"
expect_error --live-dp2 'Connect exactly one'
mv "$app/et5-companion" "$app/unavailable"
expect_error --simulate 'missing'
echo 'unrelated' > "$entry"
if bash install-kde.sh 2>/dev/null; then exit 1; fi
grep -Fxq unrelated "$entry"
echo 'KDE launcher and installation checks passed.'
