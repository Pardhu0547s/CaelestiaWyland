pragma Singleton

import QtQuick
import Quickshell
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import Caelestia.Services
import qs.services
import qs.utils
import qs.modules.launcher

Searcher {
    id: root

    function transformSearch(search: string): string {
        return search.slice(GlobalConfig.launcher.actionPrefix.length);
    }

    // What this port adds. GNOME has to start those with "gnome", see `gnome.tool` in the bridge
    readonly property list<var> gnomeActions: [
        {
            name: "Screenshot",
            icon: "screenshot_region",
            description: "Capture an area or a window",
            command: ["gnome", "take-screenshot"]
        },
        {
            name: "Annotate",
            icon: "draw",
            description: "Capture an area or a window and draw on it",
            command: ["gnome", "annotate"]
        },
        {
            name: "Pick colour",
            icon: "colorize",
            description: "Copy the colour of a pixel",
            command: ["gnome", "pick-colour"]
        },
        {
            name: "Clipboard",
            icon: "content_paste",
            description: "Copy something from the clipboard history",
            command: ["autocomplete", "clip"]
        },
        {
            name: "Clear clipboard",
            icon: "delete_sweep",
            description: "Delete the whole clipboard history",
            command: ["cliphist", "wipe"]
        },
        {
            name: "Emoji",
            icon: "mood",
            description: "Find an emoji and copy it",
            command: ["autocomplete", "emoji"]
        }
    ]

    list: variants.instances
    useFuzzy: GlobalConfig.launcher.useFuzzy.actions

    Variants {
        id: variants

        model: {
            const enableDangerous = GlobalConfig.launcher.enableDangerousActions;
            return [...GlobalConfig.launcher.actions.values.filter(a => a.enabled && (enableDangerous || !a.dangerous)), ...root.gnomeActions];
        }

        Action {}
    }

    component Action: QtObject {
        required property var modelData
        readonly property string name: modelData.name ? Tr.trMarked(modelData.name) : Tr.trCtx("Unnamed", "launcher action with no name")
        readonly property string desc: modelData.description ? Tr.trMarked(modelData.description) : Tr.trCtx("No description", "launcher action with no description")
        readonly property string icon: modelData.icon ?? "help_outline"
        readonly property list<string> command: modelData.command ?? []
        readonly property bool enabled: modelData.enabled ?? true
        readonly property bool dangerous: modelData.dangerous ?? false

        function onClicked(list: AppList): void {
            if (command.length === 0)
                return;

            if (command[0] === "autocomplete" && command.length > 1) {
                list.search.text = `${GlobalConfig.launcher.actionPrefix}${command[1]} `;
            } else if (command[0] === "setMode" && command.length > 1) {
                list.screenState.launcher = false;
                Colours.setMode(command[1] === "light" ? ColoursImpl.Light : ColoursImpl.Dark);
            } else if (command[0] === "gnome" && command.length > 1) {
                list.screenState.launcher = false;
                Hypr.dispatch(`gnome.tool("${command[1]}")`);
            } else if (command[0] === "ipc" && command.length > 2) {
                list.screenState.launcher = false;
                InternalIpc.call(command[1], command[2], command.slice(3));
            } else {
                list.screenState.launcher = false;
                if (!SessionManager.exec(command))
                    Quickshell.execDetached(command);
            }
        }
    }
}
