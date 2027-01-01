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

if [[ ${1-} == --uninstall ]]; then
    rm -rf "$extension"
    rm -f "$settings" "${former[@]}"
    compile
    echo "Removed. The login screen is as before."
    exit
fi

user=${SUDO_USER:-${root:+$USER}}
: "${user:?run this with sudo from your own account}"
home=$(getent passwd "$user" | cut -d: -f6)
[[ -z $root ]] || home=$HOME
install -d "$extension" "$db/gdm.d/locks" "$(dirname "$profile")"
install -m 644 -t "$extension" "$source"/{extension.js,metadata.json,style.css}
# These two are yours, so that they can follow a new wallpaper, and are made with your own rights only
for file in scheme.json wallpaper; do
    : > "$extension/$file"
    chown "$user" "$extension/$file"
done
if [[ $EUID == 0 ]]; then as_user=(runuser -u "$user" --); else as_user=(); fi
"${as_user[@]}" env HOME="$home" CAELESTIA_LOGIN_DIR="$extension" "$(dirname "$(readlink -f "$0")")/login-look" ||
    echo "the login screen uses its default colours" >&2
printf '[org/gnome/shell]\nenabled-extensions=["%s"]\ndisable-user-extensions=false\n' "$uuid" > "$settings"
rm -f "${former[@]}"
# Ubuntu's own profile does not read these settings
if [[ ! -e $profile ]]; then
    printf 'user-db:user\nsystem-db:gdm\nfile-db:/var/lib/gdm3/greeter-dconf-defaults\n' > "$profile"
fi
compile
echo "Installed. It shows the next time you log out. Choose its wallpaper in Caelestia's settings, under Wallpaper & style."
echo "To undo: sudo $(readlink -f "$0") --uninstall"
echo "Should you ever be stuck at the login screen, press Ctrl+Alt+F3, log in and run that."
