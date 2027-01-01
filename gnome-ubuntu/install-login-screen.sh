#!/usr/bin/env bash
# Makes GDM's login screen look like Caelestia's lock screen. GDM still checks the password.
# usage: sudo install-login-screen.sh [--uninstall]
set -euo pipefail

root=${ROOT-} # a folder to install to instead, for the tests
source=$(dirname "$(readlink -f "$0")")/../gnome/login
uuid=caelestia-login@caelestia-dots.github.io
extension=$root/usr/share/gnome-shell/extensions/$uuid
db=$root/etc/dconf/db
profile=$root/etc/dconf/profile/gdm
# The app GDM Settings deletes all files that come after its own, 95-gdm-settings, including locks
settings=$db/gdm.d/90-caelestia-login
former=("$db/gdm.d/96-caelestia-login" "$db/gdm.d/locks/96-caelestia-login")
# Fluid Glass turns itself on here with a file that wins over ours, and a service rewrites it
fluid=$db/gdm.d/99-fluid-glass
fluid_unit=fluid-glass-login-sync.path
aside=$root/var/lib/caelestia-login

if [[ $EUID != 0 && -z $root ]]; then
    echo "run this with sudo" >&2
    exit 1
fi

# Only the login screen's settings. `dconf update` would touch those of open sessions, too.
compile() {
    local new
    new=$(mktemp "$db/.gdm.XXXXXX")
    if ! dconf compile "$new" "$db/gdm.d"; then
        rm -f "$new"
        echo "the login screen's settings could not be built; it stays as it was" >&2
        return 1
    fi
    chmod 644 "$new"
    mv -f "$new" "$db/gdm"
}
unit() {
    [[ -n $root || ! -e /etc/systemd/system/$fluid_unit ]] || systemctl "$1" --now "$fluid_unit"
}

if [[ ${1-} == --uninstall ]]; then
    rm -rf "$extension"
    rm -f "$settings" "${former[@]}"
    if [[ -e $aside/99-fluid-glass ]]; then
        mv "$aside/99-fluid-glass" "$fluid"
        unit enable
    fi
    compile
    echo "Removed. The login screen is as before."
    exit
fi

user=${SUDO_USER:-${root:+$USER}}
: "${user:?run this with sudo from your own account}"
scheme=$(getent passwd "$user" | cut -d: -f6)/.local/state/caelestia/scheme.json
install -d "$extension" "$db/gdm.d/locks" "$(dirname "$profile")"
install -m 644 -t "$extension" "$source"/{extension.js,metadata.json,style.css}
# Your current colours, read with your own rights
if [[ $EUID == 0 ]]; then as_user=(runuser -u "$user" --); else as_user=(); fi
"${as_user[@]}" cat "$scheme" > "$extension/scheme.json" || rm -f "$extension/scheme.json"
if [[ -e $fluid ]]; then
    unit disable
    install -d "$aside"
    mv "$fluid" "$aside/"
    echo "Fluid Glass is off on the login screen. Its settings are kept in $aside."
fi
printf '[org/gnome/shell]\nenabled-extensions=["%s"]\ndisable-user-extensions=false\n' "$uuid" > "$settings"
rm -f "${former[@]}"
# Ubuntu's own profile does not read these settings
if [[ ! -e $profile ]]; then
    printf 'user-db:user\nsystem-db:gdm\nfile-db:/var/lib/gdm3/greeter-dconf-defaults\n' > "$profile"
fi
compile
echo "Installed. It shows the next time you log out. Run this again to update its colours."
echo "To undo: sudo $(readlink -f "$0") --uninstall"
echo "Should you ever be stuck at the login screen, press Ctrl+Alt+F3, log in and run that."
