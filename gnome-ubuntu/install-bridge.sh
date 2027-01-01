#!/bin/sh
# Builds and installs the GNOME bridge and extension for the current user.
set -e
here=$(cd "$(dirname "$0")" && pwd)
lib="$HOME/.local/lib/caelestia-gnome"
ext="$HOME/.local/share/gnome-shell/extensions/caelestia-gnome@local"
PATH="$HOME/.cargo/bin:$PATH" cargo build --release --quiet --manifest-path "$here/caelestia-gnome-bridge/Cargo.toml"
mkdir -p "$lib/bin" "$ext"
install -m755 "$here/caelestia-gnome-bridge/target/release/caelestia-gnome-bridge" "$lib/caelestia-gnome-bridge"
ln -sf ../caelestia-gnome-bridge "$lib/bin/hyprctl"
install -m755 "$here/recorder/gpu-screen-recorder" "$lib/bin/gpu-screen-recorder"
cp "$here/extension/caelestia-gnome@local/"* "$ext/"
rm -f "$lib/login-colours" # its former name
install -m755 "$here/login-look" "$lib/login-look"
echo "Installed. Log out and back in to load changes to the extension."
