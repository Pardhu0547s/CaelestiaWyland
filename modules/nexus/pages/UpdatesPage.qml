pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.modules.nexus.common

// Lists what dnf and Flatpak have ready. GNOME's Software does the installing.
PageBase {
    id: root

    property list<var> dnfUpdates
    property list<var> flatpakUpdates
    readonly property list<var> updates: [...dnfUpdates, ...flatpakUpdates]
    readonly property bool checking: dnfLister.running || flatpakLister.running

    function parse(text: string): var {
        return text.split("\n").filter(l => l).map(l => l.split("|")).map(l => ({
                    name: l[0],
                    from: l[1],
                    to: l[2]
                }));
    }

    title: Tr.tr("Updates")

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        Process {
            id: dnfLister

            running: true
            environment: ({
                    LC_ALL: "C.UTF-8"
                })
            command: ["sh", "-c", `
                dnf -q repoquery --upgrades --latest-limit=1 --queryformat '%{name}|%{evr}\\n' 2>/dev/null | sort -u | while IFS='|' read -r name new; do
                    echo "$name|$(rpm -q --queryformat '%{evr}\\n' "$name" | tail -1)|$new"
                done`]
            stdout: StdioCollector {
                onStreamFinished: root.dnfUpdates = root.parse(text)
            }
        }

        Process {
            id: flatpakLister

            running: true
            environment: ({
                    LC_ALL: "C.UTF-8"
                })
            command: ["sh", "-c", "timeout 30 flatpak remote-ls --updates --app --columns=name,version 2>/dev/null | awk -F'\\t' '{ print $1 \"||\" $2 }'"]
            stdout: StdioCollector {
                onStreamFinished: root.flatpakUpdates = root.parse(text)
            }
        }

        InfoRow {
            first: true
            icon: root.updates.length > 0 ? "update" : "check_circle"
            label: root.updates.length > 0 ? Tr.tr("Updates available: %1").arg(root.updates.length) : root.checking ? Tr.tr("Checking for updates…") : Tr.tr("Everything is up to date")
        }

        RowButton {
            icon: "refresh"
            text: Tr.tr("Check again")
            subtext: Tr.tr("Refresh this list")
            disabled: root.checking
            onClicked: {
                dnfLister.running = true;
                flatpakLister.running = true;
            }
        }

        NavRow {
            last: true
            icon: "system_update_alt"
            text: Tr.tr("Install updates")
            subtext: Tr.tr("Opens GNOME's Software")
            onClicked: Quickshell.execDetached(["gnome-software", "--mode=updates"])
        }

        SectionHeader {
            visible: root.updates.length > 0
            text: Tr.tr("Available")
        }

        Repeater {
            id: list

            model: root.updates

            InfoRow {
                required property var modelData
                required property int index

                first: index === 0
                last: index === list.count - 1
                icon: modelData.from ? "package_2" : "deployed_code"
                label: modelData.name
                subtext: modelData.from ? Tr.tr("Installed: %1").arg(modelData.from) : Tr.tr("Flatpak app")
                value: modelData.to
            }
        }
    }
}
