pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.modules.nexus.common

PageBase {
    id: root

    // Turning this one off would close the shell, and this page with it
    readonly property string ownId: "caelestia-gnome@caelestia-dots.github.io"
    property list<var> extensions

    function parse(text: string): var {
        const found = [];
        for (const line of text.split("\n")) {
            const field = line.match(/^  (Name|Description|Enabled|State): (.*)$/);
            if (field && found.length > 0)
                found[found.length - 1][field[1].toLowerCase()] = field[2];
            else if (/^\S+@\S+$/.test(line))
                found.push({
                    id: line
                });
        }
        return found.filter(e => e.name).sort((a, b) => a.name.localeCompare(b.name));
    }

    title: Tr.tr("Extensions")

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        Process {
            id: lister

            running: true
            environment: ({
                    LC_ALL: "C.UTF-8"
                })
            command: ["gnome-extensions", "list", "--details"]
            stdout: StdioCollector {
                onStreamFinished: root.extensions = root.parse(text)
            }
        }

        Process {
            id: setter

            onExited: lister.running = true
        }

        SectionHeader {
            first: true
            text: Tr.tr("Docks and top bars from other extensions can overlap Caelestia")
        }

        Repeater {
            id: list

            model: root.extensions

            ToggleRow {
                required property var modelData
                required property int index

                first: index === 0
                last: index === list.count - 1
                text: modelData.name
                subtext: modelData.id === root.ownId ? Tr.tr("Runs this shell, so it can't be turned off here") : modelData.state === "ERROR" ? Tr.tr("Stopped because of an error") : modelData.description ?? ""
                checked: modelData.enabled === "Yes"
                disabled: modelData.id === root.ownId || setter.running
                onToggled: {
                    setter.command = ["gnome-extensions", checked ? "enable" : "disable", modelData.id];
                    setter.running = true;
                }
            }
        }
    }
}
