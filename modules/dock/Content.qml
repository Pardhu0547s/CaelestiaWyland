pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import qs.components
import qs.components.controls
import qs.services
import qs.modules.launcher.services

Item {
    id: root

    required property ShellScreen screen
    required property ScreenState screenState
    required property bool hovered

    property string menuApp
    readonly property bool menuOpen: menuApp !== ""
    readonly property real barWidth: row.implicitWidth + Tokens.padding.medium * 2
    readonly property real barHeight: iconSize + Tokens.padding.small * 4
    // Smaller icons once half the screen is full
    readonly property real iconSize: Math.max(20, Math.min(Dock.settings.iconSize, screen.width / 2 / Math.max(1, Dock.apps.length) - Tokens.padding.small * 2))

    function closeMenu(): void {
        menuApp = "";
    }

    implicitWidth: Math.max(row.implicitWidth, menuOpen ? menu.implicitWidth : 0) + Tokens.padding.medium * 2
    implicitHeight: barHeight + (menuOpen ? menu.implicitHeight + Tokens.padding.medium : 0)

    onHoveredChanged: {
        if (hovered)
            menuCloser.stop();
        else
            menuCloser.restart();
    }

    Behavior on implicitWidth {
        Anim {}
    }

    Behavior on implicitHeight {
        Anim {}
    }

    Timer {
        id: menuCloser

        interval: 600
        onTriggered: root.closeMenu()
    }

    RowLayout {
        id: menu

        readonly property var windows: root.menuOpen ? Dock.windowsOf(root.menuApp) : []
        readonly property DesktopEntry entry: root.menuOpen ? Dock.entryFor(root.menuApp) : null
        readonly property bool pinned: Dock.isPinned(root.menuApp)

        anchors.top: parent.top
        anchors.topMargin: Tokens.padding.medium
        anchors.horizontalCenter: parent.horizontalCenter
        visible: root.menuOpen
        spacing: Tokens.spacing.small

        StyledText {
            Layout.leftMargin: Tokens.padding.small
            Layout.rightMargin: Tokens.padding.small
            Layout.maximumWidth: 200
            text: Dock.nameOf(root.menuApp)
            font: Tokens.font.body.medium
            elide: Text.ElideRight
        }

        IconTextButton {
            visible: menu.entry
            icon: "add"
            text: menu.windows.length ? Tr.tr("New window") : Tr.tr("Open")
            type: TextButton.Tonal
            onClicked: {
                Apps.launch(menu.entry);
                root.closeMenu();
            }
        }

        IconButton {
            visible: menu.pinned
            icon: "chevron_left"
            type: IconButton.Text
            disabled: Dock.pinned[0] === root.menuApp
            onClicked: Dock.movePinned(root.menuApp, -1)
        }

        IconTextButton {
            visible: menu.entry
            icon: menu.pinned ? "keep_off" : "keep"
            text: menu.pinned ? Tr.tr("Unpin") : Tr.tr("Pin")
            type: TextButton.Tonal
            onClicked: {
                Dock.setPinned(root.menuApp, !menu.pinned);
                root.closeMenu();
            }
        }

        IconButton {
            visible: menu.pinned
            icon: "chevron_right"
            type: IconButton.Text
            disabled: Dock.pinned[Dock.pinned.length - 1] === root.menuApp
            onClicked: Dock.movePinned(root.menuApp, 1)
        }

        IconTextButton {
            visible: menu.windows.length > 0
            icon: "close"
            text: menu.windows.length > 1 ? Tr.tr("Close all") : Tr.tr("Close")
            type: TextButton.Tonal
            onClicked: {
                menu.windows.forEach(w => Dock.close(w));
                root.closeMenu();
            }
        }
    }

    Row {
        id: row

        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        height: root.barHeight

        Repeater {
            model: ScriptModel {
                values: Dock.apps
            }

            DockItem {
                required property string modelData

                app: modelData
                iconSize: root.iconSize
                height: root.barHeight
                labelled: !root.menuOpen
                onMenuRequested: root.menuApp = root.menuApp === app ? "" : app
                onUsed: root.closeMenu()
            }
        }
    }
}
