# Caelestia on GNOME Wayland (Ubuntu)

Runs the Caelestia shell inside a normal GNOME session. Hyprland is not needed.

This is the Ubuntu version. [`../gnome`](../gnome/README.md) is a separate one, built for Fedora; the lock
screen, login screen and wallpaper sync here come from it. Do not turn both extensions on together.

Caelestia expects Hyprland and Wayland protocols that GNOME does not have. Four pieces fill the gap:

- **`caelestia-gnome-bridge/`** (Rust) sits between Quickshell and GNOME. It turns layer surfaces into
  ordinary windows and answers Hyprland's IPC from GNOME's state.
- **`extension/`** (GNOME Shell extension) starts the bridge, places Caelestia's windows, and handles
  shortcuts, workspaces, brightness, screenshots, window previews and the clipboard history.
- **`recorder/`** stands in for gpu-screen-recorder, which would ask for permission each time on GNOME.
- **`shell-patches/`** are changes to the shell for GNOME. They are applied to the installed copy, so the
  shell in this repository still works on Hyprland.

## Tested on

One laptop: Ubuntu 26.10, GNOME Shell 51, Intel graphics. The extension only declares support for GNOME 51.

## Shortcuts

| Keys | Opens |
| --- | --- |
| Super | Launcher |
| Super+G | Dashboard |
| Super+B | Sidebar |
| Super+U | Utilities |
| Super+K | All panels |
| Super+I | Settings |
| Super+X | Session menu |
| Super+Shift+S | Screenshot of a region or window, copied to the clipboard |
| Super+Shift+Z | Sets the current window aside, or takes it back |
| Super+Z | Shows or hides the windows set aside |
| Super+Shift+R | Starts or ends a recording of the screen, without sound |
| Super+Shift+V | Clipboard history |
| Super+Shift+E | Emoji |
| Super+Shift+C | Copies the colour of the pixel you click |

Print still opens GNOME's own screenshot tool. In the launcher, `>clip ` opens the clipboard history, `>emoji `
finds emoji and `>screenshot` captures a region to draw on.

To change shortcuts or turn off parts of the port, create `~/.config/caelestia/gnome.json` and log in again.
It may contain any of these; `null` removes a shortcut, and the names are at the top of `extension.js`:

```json
{
    "shortcuts": { "<Super>g": "sidebar", "<Super>k": null },
    "hideAppGrid": false,
    "hideOverviewBar": false,
    "syncWallpaper": false,
    "syncStyle": false,
    "styleDialogs": false,
    "syncAccent": false
}
```

## Install

### 1. Packages

```sh
sudo apt install \
    build-essential clang cmake ninja-build meson pkg-config fish ddcutil brightnessctl \
    lm-sensors libsensors-dev libaubio-dev libpipewire-0.3-dev libqalculate-dev \
    qt6-base-dev qt6-base-private-dev qt6-declarative-dev qt6-declarative-private-dev \
    qt6-wayland-dev qt6-wayland-private-dev qt6-shadertools-dev qt6-multimedia-dev \
    qt6-image-formats-plugins qt6-svg-dev qt6-l10n-tools qt6-tools-dev libqt6sql6-sqlite \
    libcli11-dev libjemalloc-dev libpolkit-agent-1-dev libpolkit-gobject-1-dev \
    libpam0g-dev libdrm-dev libgbm-dev libegl-dev libvulkan-dev libxcb1-dev \
    libglib2.0-dev wayland-protocols libwayland-dev libwayland-bin spirv-tools \
    libcpptrace-dev libfftw3-dev libiniparser-dev libasound2-dev libpulse-dev \
    libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libtomlplusplus-dev \
    qml6-module-qtquick-effects qml6-module-qtquick-shapes qml6-module-qtquick-layouts \
    qml6-module-qtquick-controls qml6-module-qtquick-templates \
    qml6-module-qtquick-window qml6-module-qtmultimedia qml6-module-qtcore \
    qml6-module-qtqml-workerscript slurp wl-clipboard cliphist fuzzel foot
```

Rust is needed too, from <https://rustup.rs>.

### 2. Libraries and programs

```sh
./gnome-ubuntu/build.sh
```

This downloads and builds FTXUI, cava, Caelestia's library, m3shapes, Quickshell, Caelestia's CLI and the
shell's plugin at versions that work together, with the patches from this folder, and installs them to
`~/.local`. It takes about six minutes on a fast laptop.

After an update of Qt, Quickshell may no longer start. Then run `./gnome-ubuntu/build.sh quickshell plugin`.

### 3. Shell, bridge and extension

```sh
./gnome-ubuntu/install-shell.sh
./gnome-ubuntu/install-bridge.sh
```

Log out and back in, then turn the extension on. Other docks and top bars overlap Caelestia, so turn
Ubuntu's dock off:

```sh
gnome-extensions disable ubuntu-dock@ubuntu.com
gnome-extensions enable caelestia-gnome@local
```

## Is everything working?

```sh
./gnome-ubuntu/check.sh
```

This checks the install and the running session, and changes nothing. Run it after a restart or an update.

If Caelestia is gone after logging in, GNOME may have turned all extensions off. It does that when it does not
close properly within a minute of logging in. Caelestia prevents it once it has run for 20 seconds. Turn them on again with
`gsettings set org.gnome.shell disable-user-extensions false`.

## Lock screen

GNOME locks the session and stays in charge of it. Caelestia's lock screen is drawn on top, checks the
password, and then asks GNOME to unlock. If Caelestia crashes, the session stays locked with GNOME's own prompt.

**Ctrl+Alt+Escape shows GNOME's prompt**, in case Caelestia does not accept the password. To always use GNOME's,
set `"lock": {"enabled": false}` in `~/.config/caelestia/shell.json`.

## Wallpaper

A wallpaper chosen in GNOME is used in Caelestia, and the other way round. The same goes for the light or dark
style. Caelestia picks that to suit a new wallpaper, so GNOME's apps follow. See `gnome.json` above to turn it off.

GNOME's overview, its dialogs (logging out, passwords, running a command), its window switcher and its remaining indicators
use Caelestia's colours as well (`styleDialogs`). The accent colour of GNOME's apps becomes the closest of GNOME's
nine when Caelestia's main colour changes (`syncAccent`).

The clock on the desktop is dark on a bright part of the wallpaper and bright on a dark one.
Its colours are those of the theme, made brighter or darker until they can be read on what is behind it.
They always keep some of their colour, except on wallpapers that have none.
Where the wallpaper has both bright and dark parts, the letters are bright with a thin dark edge.
All digits take the same space, so nothing moves when the time changes.

The slideshow changes to a random wallpaper from `~/Pictures/Wallpapers` at every interval. All are shown once
before one comes again, and damaged pictures are left out. The Random button does the same once. It is in the settings (Wallpaper & style), or in
`~/.config/caelestia/slideshow.json`: `{ "enabled": true, "minutes": 30 }`. Game mode pauses it.

Animations, on the same settings page, changes the GIFs in the power menu and the dashboard.

## Dock

It takes the place of GNOME's own bar of apps, which is hidden in the overview (`hideOverviewBar` in `gnome.json`).

The dock shows pinned and open apps at the bottom of each screen. It makes room for windows and comes back when the
cursor reaches the bottom edge. Clicking an app opens it, brings its window to the front, goes on to its next window
or minimizes the only one. The middle button opens another window. The right button shows more: pin, unpin, move, close.

Settings > Panels > Dock can keep it on screen, show it at the edge only, change the size or turn it off. These are
stored in `~/.config/caelestia/dock.json`.

## Notifications

Caelestia shows all notifications, including those that GNOME and its apps hand to GNOME Shell directly.

Moving the cursor to the top right corner shows those you have received. Nothing opens there while there are none.
Settings > Panels > Sidebar turns this off; Super+B always opens the list.

## Recording, special workspace and game mode

The recorder is in the utilities panel (Super+U), and `caelestia record` does the same. It records the screen or a
region, with or without the computer's sound, to `~/Videos/Recordings`. It needs GStreamer's `x264enc` or
`openh264enc` (`gstreamer1.0-plugins-ugly` or `-bad`) and, for sound, an AAC encoder (`gstreamer1.0-libav`).

GNOME has no special workspaces, so windows set aside are minimized until you show them. `caelestia toggle NAME`
shows other ones by name. Changing workspace hides them again.

Game mode turns off GNOME's animations. The rest of what it does on Hyprland does not exist here.

## Other extensions

Buttons that other extensions add to GNOME's top panel show up above the network icon in Caelestia's bar.
Clicking one opens the extension's own menu in Caelestia's colours. Tray icons stay in Caelestia's tray.

## Login screen (optional)

```sh
sudo ./gnome-ubuntu/install-login-screen.sh
```

This gives the login screen the same look. Under Wallpaper & style in Caelestia's settings, choose whether it has
the same wallpaper and colours as the desktop, or a separate wallpaper, set with the app GDM Settings, and colours
made from that. Both follow changes while you are logged in. With a video as the wallpaper it is always separate.
GDM still checks the password. Add `--uninstall` to undo it. GDM Settings' Reset turns this off, too. The tests
use a stand-in for GDM. If you are ever stuck there, press Ctrl+Alt+F3, log in and run it with `--uninstall`.

## Tests

`cargo test` in `caelestia-gnome-bridge`, and the scripts in `tests/`, which use a separate desktop and a fake
password (they need the `dbus-daemon` package). Run no more than two at a time, as they share a limit on file
watchers:

```sh
./gnome-ubuntu/tests/test-lock
./gnome-ubuntu/tests/test-desktop
./gnome-ubuntu/tests/test-features
./gnome-ubuntu/tests/test-login
./gnome-ubuntu/tests/test-special
./gnome-ubuntu/tests/test-capture
./gnome-ubuntu/tests/test-panel
./gnome-ubuntu/tests/test-weather
./gnome-ubuntu/tests/test-clock
./gnome-ubuntu/tests/test-slideshow
./gnome-ubuntu/tests/test-restart
./gnome-ubuntu/tests/test-extras
./gnome-ubuntu/tests/test-settings
./gnome-ubuntu/tests/test-dock
./gnome-ubuntu/tests/test-wifi
./gnome-ubuntu/tests/test-xwayland
./gnome-ubuntu/tests/test-gifs
```

## Turning it off

```sh
gnome-extensions disable caelestia-gnome@local
```

GNOME's own top bar comes back straight away.

## Good to know

- The clipboard history keeps the last 200 items on disk, unencrypted. Copies that password managers mark as
  secret are skipped. `>clear` in the launcher deletes everything.
- Idle timers are left to GNOME (`config/shell.json`).
- Blur behind transparent panels, tearing and the rest of Hyprland's effects do not exist in GNOME.
- On Intel, the GPU's usage is the share of time in which it was awake.
- Any program you run can ask the bridge for a picture of the screen, as on Hyprland. GNOME normally asks first.
- After changing settings pages, run `make-search-index.py` in a patched shell to refresh the settings search.
- GNOME 51 can freeze on logout when Xwayland ends before it. The extension moves Xwayland into a systemd unit of
  its own (`caelestia-xwayland-….scope`), which ends after GNOME.
