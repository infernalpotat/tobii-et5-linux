#!/bin/bash
# Install the current offline build for this desktop account only.
set -euo pipefail
cd -- "$(dirname -- "$0")"
if (( EUID == 0 )); then echo 'Run as your desktop user.' >&2; exit 1; fi
id=local.et5.TrackingStudio
data=${XDG_DATA_HOME:-}
[[ $data == /* ]] || data="${HOME:?}/.local/share"
# The desktop entry uses a double-quoted executable with no shell expansion.
case "$data" in
    *[[:cntrl:]]*|*['"$`\%=']*) echo 'Unsupported character in the application data path.' >&2; exit 1 ;;
esac
app="$data/$id"
entry="$data/applications/$id.desktop"
icon="$data/icons/hicolor/scalable/apps/$id.svg"
for file in "$app" "$entry" "$icon" "$app/launch.sh" "$app/et5-companion"; do
    if [[ -L $file ]]; then echo "Refusing to replace a link at $file" >&2; exit 1; fi
done
for tool in cargo desktop-file-validate kbuildsycoca6 /usr/bin/kdialog /usr/bin/flock; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
cargo build --offline --locked --release --target-dir target
mkdir -p -- "$data"
stage=$(mktemp -d -- "$data/.$id.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
template=$(<"kde/$id.desktop.in")
printf '%s\n' "${template//@LAUNCHER@/"$app/launch.sh"}" > "$stage/$id.desktop"
desktop-file-validate "$stage/$id.desktop"
if [[ -e $app || -e $entry || -e $icon ]]; then
    if [[ ! -d $app || ! -f $app/launch.sh || ! -f $app/et5-companion || ! -f $icon ]] ||
       ! cmp -s "$stage/$id.desktop" "$entry"; then
        echo 'Existing launcher files differ or are incomplete. No changes made.' >&2
        exit 1
    fi
fi
install -m 755 target/release/et5-companion "$stage/et5-companion"
install -m 755 kde/launch.sh "$stage/launch.sh"
install -m 644 "kde/$id.svg" "$stage/$id.svg"
chmod 644 "$stage/$id.desktop"
mkdir -p -- "$app" "${entry%/*}" "${icon%/*}"
# Publish the entry last. Replace individual files by rename so existing sessions keep running.
mv -T -- "$stage/et5-companion" "$app/et5-companion"
mv -T -- "$stage/launch.sh" "$app/launch.sh"
mv -T -- "$stage/$id.svg" "$icon"
mv -T -- "$stage/$id.desktop" "$entry"
kbuildsycoca6
echo "Installed $entry"
