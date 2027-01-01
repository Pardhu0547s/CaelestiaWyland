#!/usr/bin/env bash
# Checks whether Caelestia is installed and working in the current GNOME session. Changes nothing.
here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
repo=$(dirname "$here")
uuid=caelestia-gnome@local
lib=$HOME/.local/lib/caelestia-gnome
ext=$HOME/.local/share/gnome-shell/extensions/$uuid
shell=${XDG_CONFIG_HOME:-$HOME/.config}/quickshell/caelestia
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$UID}
bad=0

good() { echo "  ok    $1"; }
note() { echo "  note  $1"; }
fail() { echo "  BAD   $1"; bad=$((bad + 1)); }
# usage: check "what should be" COMMAND..
check() { local what=$1; shift; if "$@" > /dev/null 2>&1; then good "$what"; else fail "$what"; fi; }

echo "Session"
check "GNOME on Wayland" test "${XDG_SESSION_TYPE-wayland}" = wayland
version=$(gnome-shell --version | grep -oE '[0-9]+' | head -1)
check "the extension supports GNOME $version" grep -q "\"$version\"" "$ext/metadata.json"
if [[ $(gsettings get org.gnome.shell disable-user-extensions) == true ]]; then
    # GNOME does this when it does not close properly within a minute of logging in
    fail "GNOME has turned all extensions off: gsettings set org.gnome.shell disable-user-extensions false"
fi
check "the extension is on" bash -c "gnome-extensions info $uuid | grep -q 'State: ACTIVE'"
check "Quickshell starts (if not, run build.sh quickshell plugin)" "$HOME/.local/bin/quickshell" --version
xwayland=$(pgrep -P "$(pgrep -U "$UID" -ox gnome-shell)" -x Xwayland)
[[ -z $xwayland ]] || check "GNOME cannot freeze on logout (if not, log out and back in)" \
    grep -q caelestia-xwayland "/proc/$xwayland/cgroup"
bridge=$(pgrep -U "$UID" -of "^$lib/caelestia-gnome-bridge ")
check "the bridge is running" test -n "$bridge"
check "the shell is running" pgrep -P "${bridge:-0}"
if [[ -n $bridge ]]; then
    check "the shell answers" bash -c "'$HOME/.local/bin/qs' -c caelestia ipc show | grep -q launcher"
    check "the bridge knows the screens" bash -c "'$lib/bin/hyprctl' -j monitors | grep -q '\"focused\":true'"
    owner=$(gdbus call --session -d org.freedesktop.DBus -o /org/freedesktop/DBus \
        -m org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.Notifications 2> /dev/null | grep -oE '[0-9]+' | tail -1)
    check "Caelestia shows the notifications" grep -q quickshell "/proc/${owner:-0}/comm"
    started=$(date -d "$(ps -o lstart= -p "$bridge")" +%s)
    newest=$(find "$ext" "$lib" "$shell" "$HOME/.local/bin/quickshell" -type f -printf '%C@\n' | sort -n | tail -1)
    if [[ ${newest%.*} -gt $started ]]; then note "a newer version is installed: log out and back in to use it"; else good "this session uses the installed version"; fi
fi

echo "Installation"
check "the bridge matches the project" cmp -s "$here/caelestia-gnome-bridge/target/release/caelestia-gnome-bridge" "$lib/caelestia-gnome-bridge"
check "the extension matches the project" diff -rq "$here/extension/$uuid" "$ext"
new=$(mktemp -d); trap 'rm -rf "$new"' EXIT
(cd "$repo" && cp -r assets components daemons modules services utils shell.qml "$new/")
for p in "$here"/shell-patches/*.patch; do patch -d "$new" -p1 -s --no-backup-if-mismatch < "$p" > /dev/null; done
sed -i 's/settings.watchFiles: true/settings.watchFiles: false/' "$new/shell.qml" # as install-shell.sh does
same() { for part in assets components daemons modules services utils shell.qml; do diff -rq "$new/$part" "$shell/$part" || return 1; done; }
check "the shell matches the project" same
for f in config.json shell.json gnome.json; do
    [[ ! -e $HOME/.config/caelestia/$f ]] || check "$f can be read" python3 -Im json.tool "$HOME/.config/caelestia/$f"
done
missing=()
for c in foot fish cliphist wl-copy notify-send nmcli gnome-calculator gst-launch-1.0; do command -v "$c" > /dev/null || missing+=("$c"); done
if [[ ${#missing[@]} -eq 0 ]]; then good "the helper programs are there"; else fail "missing programs: ${missing[*]}"; fi
if gst-inspect-1.0 x264enc &> /dev/null || gst-inspect-1.0 openh264enc &> /dev/null; then good "the recorder has a video encoder"; else fail "the recorder has a video encoder"; fi
login=/usr/share/gnome-shell/extensions/caelestia-login@caelestia-dots.github.io
if [[ -d $login ]]; then
    check "the login screen matches the project" cmp -s "$repo/gnome/login/extension.js" "$login/extension.js"
    active=$(DCONF_PROFILE=<(printf 'user-db:none\nsystem-db:gdm\n') dconf read /org/gnome/shell/enabled-extensions 2> /dev/null)
    grep -qs "^system-db:gdm" /etc/dconf/profile/gdm || active=
    if [[ $active == *caelestia-login* ]]; then good "the login screen uses it"
    else fail "the login screen loads ${active:-nothing} instead: sudo $repo/gnome-ubuntu/install-login-screen.sh"; fi
fi

echo "Since the shell started"
if [[ -n $bridge ]]; then
    log=$("$HOME/.local/bin/quickshell" log -c caelestia 2> /dev/null | sed 's/\x1b\[[0-9;]*m//g')
    errors=$(grep -cE '^ *(ERROR|FATAL)' <<< "$log")
    if [[ $errors -eq 0 ]]; then good "no errors from the shell"; else fail "$errors errors from the shell: quickshell log -c caelestia"; fi
    journal=$(journalctl -b --no-pager "_PID=$(pgrep -U "$UID" -xo gnome-shell)" 2> /dev/null)
    # These are GNOME's own: its dash logs the first one without Caelestia, too, and its overview
    # the second one after a short swipe with three fingers
    problems=$(grep -cE 'JS ERROR|Caelestia:' <<< "$(grep -vE 'firstIcon.icon is null|Invalid overview shown transition' <<< "$journal")")
    if [[ $problems -eq 0 ]]; then good "no errors from the extension"; else fail "$problems lines about errors: journalctl -b | grep -E 'JS ERROR|Caelestia:'"; fi
    weather=$(grep 'services.weather' <<< "$log" | tail -1)
    [[ -z $weather ]] || note "weather, last problem: ${weather#*: }"
fi
echo
if [[ $bad -eq 0 ]]; then echo "Everything is fine."; else echo "$bad problems."; exit 1; fi
