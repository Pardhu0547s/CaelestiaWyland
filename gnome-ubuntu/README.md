# Caelestia on GNOME Wayland (Ubuntu)

Runs the Caelestia shell inside a normal GNOME session. Hyprland is not needed.

This is the Ubuntu version. [`../gnome`](../gnome/README.md) is a separate one, built for Fedora; the lock
screen, login screen and wallpaper sync here come from it. Do not turn both extensions on together.

Caelestia expects Hyprland and Wayland protocols that GNOME does not have. Three pieces fill the gap:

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

Print still opens GNOME's own screenshot tool. In the launcher, `>clip ` opens the clipboard history, `>emoji `
finds emoji and `>screenshot` captures a region to draw on. To change the shortcuts, edit `SHORTCUTS` at the top of `extension.js`.

## Install

These are the versions and options of the working install. The commands for step 2 were put together from that
install's build settings and have not been run again from start to finish on a clean system.

### 1. Packages

```sh
sudo apt install \
    build-essential clang cmake ninja-build meson pkg-config fish ddcutil brightnessctl \
    lm-sensors libsensors-dev libaubio-dev libpipewire-0.3-dev libqalculate-dev swappy \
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

Build these in this order, each at the given commit:

| Project | Commit | Extra CMake options |
| --- | --- | --- |
| [FTXUI](https://github.com/ArthurSonzogni/FTXUI) | `f921fad2` | `-DCMAKE_POSITION_INDEPENDENT_CODE=ON -DFTXUI_BUILD_EXAMPLES=OFF -DFTXUI_BUILD_DOCS=OFF` |
| [cava](https://github.com/LukashonakV/cava) | `8d6e963d` | built with its own instructions, as a library |
| [caelestia lib](https://github.com/caelestia-dots/lib) | `4b30efa6` | `-DINSTALL_SUDOERS=OFF -DINSTALL_QMLDIR=lib/qt6/qml` |
| [m3shapes](https://github.com/soramanew/m3shapes) | `32ad9ce3` | `-DINSTALL_QMLDIR=lib/qt6/qml` |
| [Quickshell](https://git.outfoxxed.me/quickshell/quickshell) | `9b0f339b` | `-DCMAKE_CXX_COMPILER=clang++ -DCMAKE_CXX_FLAGS=-pthread -DINSTALL_QML_PREFIX=lib/qt6/qml` |
| [caelestia cli](https://github.com/caelestia-dots/cli) | `1d306637` | |
| this repository | | `-DENABLE_MODULES=plugin -DCMAKE_CXX_FLAGS="-isystem $HOME/.local/include"` |

Before building, apply `quickshell-local.patch` to Quickshell, `lib-gnome.patch` to the lib and
`cli-gnome.patch` to the CLI with `git apply`. Then, in each project:

```sh
cmake -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$HOME/.local" \
    -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$HOME/.local" EXTRA_OPTIONS
cmake --build build && cmake --install build
```

Rebuild Quickshell after Qt updates.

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

## Lock screen

GNOME locks the session and stays in charge of it. Caelestia's lock screen is drawn on top, checks the
password, and then asks GNOME to unlock. If Caelestia crashes, the session stays locked with GNOME's own prompt.

**Ctrl+Alt+Escape shows GNOME's prompt**, in case Caelestia does not accept the password. To always use GNOME's,
set `"lock": {"enabled": false}` in `~/.config/caelestia/shell.json`.

## Wallpaper

A wallpaper chosen in GNOME is used in Caelestia, and the other way round. To turn that off, set
`SYNC_WALLPAPER` to `false` at the top of `extension.js`. `HIDE_APP_GRID` there brings GNOME's app grid back.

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

This gives the login screen the same look, with your current colours. GDM still checks the password. Add
`--uninstall` to undo it. It has only been tested with a stand-in for GDM. If you are ever stuck there, press
Ctrl+Alt+F3, log in and run it with `--uninstall`.

## Tests

`cargo test` in `caelestia-gnome-bridge`, and the scripts in `tests/`, which use a separate desktop and a fake
password (they need the `dbus-daemon` package):

```sh
./gnome-ubuntu/tests/test-lock
./gnome-ubuntu/tests/test-desktop
./gnome-ubuntu/tests/test-features
./gnome-ubuntu/tests/test-login
./gnome-ubuntu/tests/test-special
./gnome-ubuntu/tests/test-capture
./gnome-ubuntu/tests/test-panel
./gnome-ubuntu/tests/test-weather
./gnome-ubuntu/tests/test-restart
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
- Any program you run can ask the bridge for a picture of the screen, as on Hyprland. GNOME normally asks first.
- After changing settings pages, run `make-search-index.py` in a patched shell to refresh the settings search.
