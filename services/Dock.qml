pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io
import qs.services
import qs.utils

// The apps in the dock and its settings, which are in dock.json
Singleton {
    id: root

    readonly property alias settings: adapter
    readonly property bool enabled: adapter.enabled
    readonly property bool always: enabled && adapter.show === "always"
    readonly property list<string> pinned: {
        const installed = new Set(DesktopEntries.applications.values.map(a => a.id)); // Empty at first
        return adapter.pinned.filter(id => installed.has(id));
    }
    property real reserved
    property size bar // without its menu

    // Identifiers of apps: those of their desktop files, or else of their windows
    readonly property list<string> apps: {
        DesktopEntries.applications.values; // Windows are matched with these
        const running = Hypr.toplevels.values.filter(t => t.lastIpcObject.class).map(t => appOf(t));
        return [...new Set([...pinned, ...running])];
    }

    function nameOf(app: string): string {
        return entryFor(app)?.name ?? (app === "org.quickshell" ? "Caelestia" : app);
    }

    function iconOf(app: string): string {
        return entryFor(app)?.icon ?? (app === "org.quickshell" ? "org.gnome.Settings" : app);
    }

    function entryFor(app: string): DesktopEntry {
        return DesktopEntries.byId(app) ?? DesktopEntries.heuristicLookup(app);
    }

    function appOf(win: HyprlandToplevel): string {
        const name = win.lastIpcObject.class;
        return DesktopEntries.heuristicLookup(name)?.id ?? name;
    }

    function windowsOf(app: string): list<HyprlandToplevel> {
        return Hypr.toplevels.values.filter(t => t.lastIpcObject.class && appOf(t) === app).sort((a, b) => a.lastIpcObject.focusHistoryID - b.lastIpcObject.focusHistoryID);
    }

    function isPinned(app: string): bool {
        return adapter.pinned.includes(app);
    }

    function setPinned(app: string, pin: bool): void {
        adapter.pinned = pin ? [...adapter.pinned.filter(a => a !== app), app] : adapter.pinned.filter(a => a !== app);
        file.writeAdapter();
    }

    function movePinned(app: string, by: int): void {
        const list = [...pinned];
        const from = list.indexOf(app);
        const to = from + by;
        if (from < 0 || to < 0 || to >= list.length)
            return;
        list.splice(to, 0, ...list.splice(from, 1));
        adapter.pinned = list;
        file.writeAdapter();
    }

    function save(name: string, value: var): void {
        adapter[name] = value;
        file.writeAdapter();
    }

    function focus(win: HyprlandToplevel): void {
        Hypr.dispatch(`hl.dsp.focus({ window = "address:0x${win.address}" })`);
    }

    function minimize(win: HyprlandToplevel): void {
        Hypr.dispatch(`hl.dsp.window.minimize({ window = "address:0x${win.address}" })`);
    }

    function close(win: HyprlandToplevel): void {
        Hypr.dispatch(`hl.dsp.window.kill({ window = "address:0x${win.address}" })`);
    }

    FileView {
        id: file

        path: `${Paths.config}/dock.json`
        printErrors: false
        watchChanges: true
        onFileChanged: reload()

        JsonAdapter {
            id: adapter

            property bool enabled: true
            // "free" while no window is in the way, "always", or "hover" at the edge of the screen
            property string show: "free"
            property int iconSize: 44
            property list<string> pinned: ["org.gnome.Nautilus", "org.mozilla.firefox", "firefox", "brave-browser", "google-chrome", "org.gnome.Ptyxis", "org.gnome.TextEditor", "org.gnome.Settings"]
        }
    }
}
