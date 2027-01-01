pragma ComponentBehavior: Bound

import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import qs.components.controls
import qs.services
import qs.modules.nexus.common

PageBase {
    id: root

    title: Tr.tr("Dock")
    isSubPage: true

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        ToggleRow {
            first: true
            text: Tr.trCtx("Enabled", "toggle label")
            subtext: Tr.tr("Show pinned and open apps at the bottom of the screen")
            checked: Dock.enabled
            onToggled: Dock.save("enabled", checked)
        }

        SelectRow {
            label: Tr.tr("Show the dock")
            subtext: Tr.tr("It always appears when the cursor reaches the bottom edge")
            menuItems: [free, always, hover]
            active: menuItems.find(i => i.value === Dock.settings.show) ?? free
            onSelected: item => Dock.save("show", item.value)

            MenuItem {
                id: free

                text: Tr.tr("When no window is in the way")
                value: "free"
            }

            MenuItem {
                id: always

                text: Tr.tr("Always")
                value: "always"
            }

            MenuItem {
                id: hover

                text: Tr.tr("Only at the edge")
                value: "hover"
            }
        }

        StepperRow {
            last: true
            label: Tr.tr("Icon size")
            subtext: Tr.tr("Icons get smaller when there are many")
            value: Dock.settings.iconSize
            from: 24
            to: 72
            stepSize: 4
            onMoved: v => Dock.save("iconSize", v)
        }
    }
}
