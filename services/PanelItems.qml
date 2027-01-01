pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Io

// Buttons that GNOME extensions added to the top panel. Empty on Hyprland.
Singleton {
    id: root

    property var items: []
    // One object for each button that stays the same while its icon or text changes
    property var entries: []
    property bool notified

    function get(role: string): var {
        return items.find(i => i.id === role) ?? null;
    }

    function open(role: string): void {
        Hyprland.dispatch(`gnome.panel.open(${Hypr.luaString(role)})`);
    }

    function load(json: string): void {
        let list = [];
        try {
            list = JSON.parse(json);
        } catch (e) {
            // Hyprland's hyprctl does not know the request
        }
        if (!Array.isArray(list))
            list = [];
        const old = entries;
        items = list;
        if (list.length !== old.length || list.some((item, i) => item.id !== old[i].role))
            entries = list.map(item => old.find(e => e.role === item.id) ?? {
                    id: "panelItem",
                    role: item.id
                });
    }

    Connections {
        function onRawEvent(event: HyprlandEvent): void {
            if (event.name === "panelitems") {
                root.notified = true;
                root.load(event.data);
            }
        }

        target: Hyprland
    }

    Process {
        running: true
        command: ["hyprctl", "-j", "panelitems"]
        stdout: StdioCollector {
            onStreamFinished: {
                // The event may have overtaken this older answer
                if (!root.notified)
                    root.load(text);
            }
        }
    }
}
