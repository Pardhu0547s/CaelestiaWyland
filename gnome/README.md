# Caelestia on GNOME (Wayland)

Runs Caelestia on GNOME Shell. Its QML is the original but for a few additions: other
extensions' buttons in the bar, scrolling through wallpapers, a clearer lock screen, and
following GNOME's brightness keys. Mutter has neither layer-shell nor
Hyprland's IPC, so the first two of these pieces supply them:

- `bridge/` (Rust) starts Quickshell and proxies its Wayland connection. It implements
  `zwlr_layer_shell_v1`, `ext_session_lock_v1`, `hyprland_focus_grab_v1` and
  `hyprland_global_shortcuts_v1`, serves Hyprland's IPC sockets, and doubles as `hyprctl`.
- `extension/` (GNOME Shell) does what only the compositor can: placing the surfaces,
  reserving space, focus, shortcuts, and reporting windows and workspaces.
- `wallpaper/` (C++) sets a wallpaper through Caelestia's library, which computes the colours.
- `scripts/caelestia` (Python) is the part of Caelestia's command line tool that the shell
  calls: screen recording.
- `login/` (GNOME Shell) is the login screen.

Apps launched from the shell connect to GNOME directly, not through the bridge.

## Use

    gnome/scripts/build                  # no root needed; Fedora
    gnome/scripts/install                # or --autostart, or --uninstall
    # log out and in once
    caelestia-gnome

Stopping `caelestia-gnome` brings the normal GNOME panel, OSD and notifications back.

| Keys | Action |
| --- | --- |
| Super (tap) | Launcher |
| Super+K | Launcher, dashboard and OSD |
| Super+Alt+D / S / U / X / N | Dashboard / sidebar / utilities / session / settings |
| Print, Super+Shift+S | Screenshot of an area or a window, saved and copied |
| Super+Shift+A | The same, and draw on it first |
| Super+Shift+C | Copy the colour of a pixel |

The screen recorder in the utilities uses GNOME's own recorder, and saves to `Videos/Recordings`.
Recording sound takes more processor time, and pausing needs `ffmpeg`.
While GNOME itself records (Print) or something shares the screen, its stop button sits at the bottom left.
Ctrl+Shift+Alt+R also stops a recording.

The overview stays on GNOME's own shortcut for it and on three-finger swipes, without the app
grid, which the launcher replaces (`hide-app-grid`). Keys and behaviour are GSettings in
`org.gnome.shell.extensions.caelestia-gnome`, for example:

    gsettings --schemadir gnome/extension/schemas set \
        org.gnome.shell.extensions.caelestia-gnome super-opens-launcher false

`caelestia-gnome ipc call drawers toggle dashboard` works for scripts.

## Wallpaper and colours

Caelestia uses GNOME's wallpaper and takes its colours from it. A wallpaper chosen in Caelestia
becomes GNOME's, too (type `>wallpaper ` in the launcher; scroll, swipe or drag the bar below to see
all of them); the setting `follow-wallpaper` turns this off. Type `>scheme` in
the launcher for other colours.

The settings (Wallpaper & style) can change the wallpaper by themselves, every 5 minutes up to once a
day. All of them are shown once before one comes again, and damaged ones are left out.

Animations on the same page changes the GIFs in the power menu and the dashboard.

Caelestia can also colour other apps (GTK, Qt, terminals, btop and more) by overwriting their
theme files. `install` turns that off; `theme.targets` in `~/.config/caelestia/config.json` has
a switch for each.

## Applications

Applications start with your own environment, not the one this port sets up for Caelestia.
`install` picks a terminal, file manager and so on if Caelestia's defaults are not installed; its
settings (Super+Alt+N) change them.

## Other extensions

Buttons that other extensions add to GNOME's top panel show up above the network icon in
Caelestia's bar, with their icon or else their text. Clicking one opens the extension's own menu
in Caelestia's colours, except for parts that the extension colours itself.
A button that has no menu of GNOME's kind is shown, but does nothing.

## Notifications

Caelestia shows all of them, also those that GNOME and its apps send to GNOME Shell only. The
setting `replace-notifications` turns this off.

They pop up at the top right and stay in the sidebar, which Super+Alt+S opens. Unlike
elsewhere, the sidebar does not open the utilities below them; those are at the bottom right
(Super+Alt+U). To open it with the
pointer in that corner, turn on hovering for the sidebar in the settings, or set
`"sidebar": { "showOnHover": true }` in `~/.config/caelestia/shell.json`.

## Dock

It shows pinned and open apps at the bottom while no window is in the way, and always when the
pointer is at that edge. A click opens the app, goes to its window or minimizes it; a right click
pins it. The settings (Panels, Dock) can keep it there, or turn it off.

## More shortcuts

| Keys | |
|---|---|
| Super+Shift+Z | Set the window aside, or take it back |
| Super+Z | Show or hide the windows that are set aside |
| Super+Shift+V | Clipboard history, also `>clip` in the launcher |
| Super+Shift+E | Emoji, also `>emoji` |
| Super+Shift+R | Start or stop recording the screen |

The clipboard history keeps the last 200 things in `~/.cache/cliphist`, which only you can read,
but not what password managers mark as secret. `>clear clipboard` empties it, and the
extension's setting `keep-clipboard-history` turns it off.

## GNOME's own colours

Light or dark follows from Caelestia to GNOME and back, and GNOME's accent colour becomes the one
closest to Caelestia's. GNOME's dialogs, window switcher and overview use Caelestia's colours. The
extension's settings `follow-style`, `follow-accent-colour` and `style-dialogs` turn these off.

These, the dock, the settings' search and several fixes come from the [Ubuntu version](../gnome-ubuntu).
After changing a settings page, run `gnome/scripts/search-index`.

## Screenshots

Caelestia's screenshot tool saves to `Pictures/Screenshots`; the launcher has it too (`>`).
Shift+Print and Alt+Print stay GNOME's, for the whole screen and the window. The extension's
`print-takes-screenshot` setting gives Print back to GNOME as well.
The idea and the colour picker come from the [Ubuntu version](../gnome-ubuntu). Only Caelestia
itself can read the screen through the bridge. Other programs can ask it to open the tool, but
nothing is saved or copied until you select an area.

## Lock screen

The picture is `~/.face`. If you have none, it becomes a link to the one from GNOME's settings.

GNOME locks the session (Super+L, idle, suspend) and stays in charge of it. Caelestia's lock
screen is only drawn above GNOME's, which passes on the input. When Caelestia has checked the
password, it asks GNOME to unlock. If Caelestia crashes, GNOME's prompt is left.

Ctrl+Alt+Escape shows GNOME's prompt, in case Caelestia does not take the password. To always
use GNOME's, put `{ "lock": { "enabled": false } }` in `~/.config/caelestia/shell.json`.

Any program running as you could ask GNOME to unlock through the extension's socket. The same
is true of `loginctl unlock-session`.

## Login screen

    sudo gnome/scripts/login-screen install      # or uninstall

This gives GDM's login screen the look of the lock screen, but keeps its
own wallpaper and takes the colours from that. Run it again after changing that wallpaper. GDM
still lists the users and checks the password. If the extension fails, its plain login screen is
left. Should you ever be stuck there, press Ctrl+Alt+F3, log in, and run it with `uninstall`.

It replaces other extensions on the login screen.

## Not available on GNOME

- Caelestia's idle actions. GNOME's settings decide when to blank, lock and suspend; "Keep awake"
  works with them.
- Compositor styling such as blur. Game mode only turns GNOME's animations off.

`gnome/scripts/check` tells whether everything is set up and running.

## Tests

    cargo test --manifest-path gnome/bridge/Cargo.toml
    gnome/scripts/test-run     # headless GNOME; does not touch your session
    gnome/scripts/test-wallpaper
    gnome/scripts/test-record  # screen recording and notifications
    gnome/scripts/test-tray    # tray icons
    gnome/scripts/test-screenshot  # screenshots, drawing on them, colour picker
    gnome/scripts/test-special # special workspaces, clipboard history, emoji, light and dark
    gnome/scripts/test-dock    # the dock, GNOME's dialogs, the settings
    gnome/scripts/test-hotplug # plugging in a monitor
    gnome/scripts/test-clock   # the clock on the desktop, on different wallpapers
    gnome/scripts/test-slideshow # changing the wallpaper by itself
    gnome/scripts/test-gifs    # other animations in the power menu
    gnome/scripts/test-wifi    # joining networks, with a stand-in for NetworkManager
    gnome/scripts/test-weather # a network that is not ready at login, and unknown cities
    gnome/scripts/test-lock    # the lock screen, with a fake password
    gnome/scripts/test-login   # colours and the login screen, with a fake GDM
    gnome/scripts/test-session DIR  # only starts such a desktop, for trying things by hand
