import QtQuick
import Quickshell
import Quickshell.Hyprland
import Caelestia.Config
import qs.components
import qs.services

Item {
    id: root

    required property ShellScreen screen
    required property ScreenState screenState
    required property bool fullscreen
    required property bool launcherSeen // It opens and closes in the same place

    property bool hovered
    readonly property HyprlandMonitor monitor: Hypr.monitorFor(screen)
    readonly property bool covered: {
        const ws = Hypr.specialWorkspaceFor(monitor) ?? monitor?.activeWorkspace;
        const top = screen.y + screen.height - height - Config.border.thickness;
        const left = screen.x + (screen.width - width) / 2;
        return Hypr.toplevels.values.some(t => {
            const w = t.lastIpcObject;
            if (!w.at || w.minimized || (t.workspace !== ws && t.workspace !== monitor?.activeWorkspace))
                return false;
            return w.at[1] + w.size[1] > top && w.at[1] < screen.y + screen.height && w.at[0] < left + width && w.at[0] + w.size[0] > left;
        });
    }
    readonly property bool shouldBeActive: {
        if (!Dock.enabled || Dock.apps.length === 0 || fullscreen || screenState.launcher || launcherSeen || screenState.session)
            return false;
        return hovered || content.menuOpen || Dock.always || (Dock.settings.show === "free" && !covered);
    }

    property real offsetScale: shouldBeActive ? 0 : 1

    onShouldBeActiveChanged: {
        if (!shouldBeActive)
            content.closeMenu();
    }

    visible: offsetScale < 1
    enabled: shouldBeActive
    anchors.bottomMargin: (-height - 5) * offsetScale
    implicitWidth: content.implicitWidth
    implicitHeight: content.implicitHeight
    opacity: screenState.launcher || launcherSeen ? 0 : 1 - offsetScale

    Binding {
        target: Dock
        property: "reserved"
        value: Dock.always && Dock.apps.length ? content.barHeight : 0
    }

    Binding {
        target: Dock
        property: "bar"
        value: Dock.enabled && Dock.apps.length && Dock.settings.show !== "hover" ? Qt.size(content.barWidth, content.barHeight) : Qt.size(0, 0)
    }

    Behavior on offsetScale {
        Anim {}
    }

    Content {
        id: content

        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        screen: root.screen
        screenState: root.screenState
        hovered: root.hovered
    }
}
