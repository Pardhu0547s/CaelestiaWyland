#!/usr/bin/env bash
# Makes GDM's login screen look like Caelestia's lock screen. GDM still checks the password.
# usage: sudo install-login-screen.sh [--uninstall]
set -euo pipefail

source=$(dirname "$(readlink -f "$0")")/../gnome/login
uuid=caelestia-login@caelestia-dots.github.io
extension=/usr/share/gnome-shell/extensions/$uuid
settings=/etc/dconf/db/gdm.d/96-caelestia-login
lock=/etc/dconf/db/gdm.d/locks/96-caelestia-login

if [[ $EUID != 0 ]]; then
    echo "run this with sudo" >&2
    exit 1
fi
if [[ ${1-} == --uninstall ]]; then
    rm -rf "$extension"
    rm -f "$settings" "$lock"
    dconf update
    echo "Removed. The login screen is as before."
    exit
fi

user=${SUDO_USER:?run this with sudo from your own account}
scheme=$(getent passwd "$user" | cut -d: -f6)/.local/state/caelestia/scheme.json
install -d "$extension" /etc/dconf/db/gdm.d/locks
install -m 644 -t "$extension" "$source"/{extension.js,metadata.json,style.css}
# Your current colours, read with your own rights
runuser -u "$user" -- cat "$scheme" > "$extension/scheme.json" || rm -f "$extension/scheme.json"
printf '[org/gnome/shell]\nenabled-extensions=["%s"]\ndisable-user-extensions=false\n' "$uuid" > "$settings"
printf '/org/gnome/shell/enabled-extensions\n/org/gnome/shell/disable-user-extensions\n' > "$lock"
dconf update
echo "Installed. It shows the next time you log out. Run this again to update its colours."
echo "To undo: sudo $(readlink -f "$0") --uninstall"
echo "Should you ever be stuck at the login screen, press Ctrl+Alt+F3, log in and run that."
