pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Hyprland
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.Scheme
import qs.components
import qs.services
import qs.modules.launcher.services

Item {
    id: root

    required property string app
    required property real iconSize
    required property bool labelled

    readonly property DesktopEntry entry: DesktopEntries.applications.values.length ? Dock.entryFor(app) : null
    readonly property list<HyprlandToplevel> windows: Dock.windowsOf(app)
    readonly property HyprlandToplevel focused: windows.find(w => w.address === Hypr.activeToplevel?.address && !w.lastIpcObject.minimized) ?? null

    signal menuRequested
    signal used

    // The latest window first. Further clicks go through the others, or minimize the only one.
    function activate(): void {
        if (windows.length === 0)
            launch();
        else if (!focused)
            Dock.focus(windows[0]);
        else if (windows.length > 1)
            Dock.focus(windows[windows.length - 1]);
        else
            Dock.minimize(focused);
    }

    function launch(): void {
        if (!entry)
            return;
        bounce.restart();
        Apps.launch(entry);
    }

    implicitWidth: iconSize + Tokens.padding.small * 2

    StateLayer {
        id: mouse

        anchors.fill: undefined
        anchors.centerIn: parent
        width: parent.width
        height: parent.width
        radius: Tokens.rounding.large
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
        onClicked: event => {
            if (event.button === Qt.RightButton) {
                root.menuRequested();
                return;
            }
            root.used();
            if (event.button === Qt.MiddleButton)
                root.launch();
            else
                root.activate();
        }
    }

    IconImage {
        id: icon

        anchors.centerIn: parent
        asynchronous: true
        source: Quickshell.iconPath(Dock.iconOf(root.app), "application-x-executable")
        implicitSize: root.iconSize
        scale: mouse.pressed ? 0.9 : 1

        Behavior on scale {
            Anim {
                type: Anim.FastSpatial
            }
        }

        SequentialAnimation on anchors.verticalCenterOffset {
            id: bounce

            running: false
            loops: 2

            Anim {
                to: -root.iconSize / 4
                type: Anim.StandardSmall
            }
            Anim {
                to: 0
                type: Anim.StandardSmall
            }
        }
    }

    // One dot for each window, and a bar for the one in use
    Row {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Tokens.padding.extraSmall
        spacing: 3

        Repeater {
            model: Math.min(3, root.windows.length)

            StyledRect {
                required property int index

                implicitWidth: root.focused && index === 0 ? 14 : 5
                implicitHeight: 5
                radius: 3
                color: root.focused ? Colours.palette.primary : Colours.palette.onSurfaceVariant

                Behavior on implicitWidth {
                    Anim {}
                }
            }
        }
    }

    StyledRect {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.top
        anchors.bottomMargin: Tokens.padding.small
        implicitWidth: label.implicitWidth + Tokens.padding.medium * 2
        implicitHeight: label.implicitHeight + Tokens.padding.extraSmall * 2
        radius: Tokens.rounding.small
        color: Colours.palette.inverseSurface
        opacity: mouse.containsMouse && root.labelled ? 1 : 0

        StyledText {
            id: label

            anchors.centerIn: parent
            text: Dock.nameOf(root.app)
            color: Colours.palette.inverseOnSurface
            font: Tokens.font.label.medium
        }

        Behavior on opacity {
            Anim {
                type: Anim.DefaultEffects
            }
        }
    }
}
