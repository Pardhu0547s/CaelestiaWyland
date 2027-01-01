#!/bin/sh
# Copies the shell from this repository and applies the GNOME patches to the copy.
# An existing shell is moved aside first. Existing settings are kept.
set -e
here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")
conf="${XDG_CONFIG_HOME:-$HOME/.config}"
dest="$conf/quickshell/caelestia"

new=$(mktemp -d)
trap 'rm -rf "$new"' EXIT
for part in assets components daemons modules services utils shell.qml LICENSE; do
    cp -r "$repo/$part" "$new/"
done
for p in "$here"/shell-patches/*.patch; do
    patch -d "$new" -p1 --no-backup-if-mismatch -s < "$p"
done
sed -i 's/settings.watchFiles: true/settings.watchFiles: false/' "$new/shell.qml"

mkdir -p "$conf/quickshell" "$conf/caelestia"
if [ -e "$dest" ]; then
    old="${XDG_STATE_HOME:-$HOME/.local/state}/caelestia-shell-$(date +%Y%m%d-%H%M%S)"
    mkdir -p "$(dirname "$old")"
    mv "$dest" "$old"
    echo "The previous shell is in $old"
fi
cp -r "$new" "$dest"
chmod 755 "$dest"

for f in config.json shell.json; do
    [ -e "$conf/caelestia/$f" ] || cp "$here/config/$f" "$conf/caelestia/$f"
done

echo "Shell installed in $dest"
