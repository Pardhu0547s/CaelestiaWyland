import QtQuick
import Quickshell
import Caelestia.Config
import Caelestia.Scheme
import qs.components
import qs.components.effects
import qs.services

// A button of a GNOME extension. It opens the extension's own menu.
Item {
    id: root

    required property string role
    required property color colour

    readonly property var info: PanelItems.get(role)
    readonly property string source: {
        const icon = info?.icon ?? "";
        return icon.startsWith("/") ? `file://${icon}` : icon ? Quickshell.iconPath(icon, true) : "";
    }

    implicitWidth: Tokens.sizes.bar.innerWidth
    implicitHeight: source ? icon.implicitHeight : label.width

    StateLayer {
        anchors.fill: undefined
        anchors.centerIn: parent
        width: root.width - Tokens.padding.extraSmall * 2
        height: root.height + Tokens.padding.small
        radius: Tokens.rounding.full
        onClicked: PanelItems.open(root.role)
    }

    ColouredIcon {
        id: icon

        anchors.centerIn: parent
        visible: root.source
        opacity: root.info?.opacity ?? 1
        implicitSize: Math.round(Tokens.font.icon.medium.pointSize * 1.1)
        source: root.source
        colour: root.colour
    }

    StyledText {
        id: label

        anchors.centerIn: parent
        visible: !root.source
        width: Math.min(implicitWidth, 120)
        elide: Text.ElideRight
        rotation: 90
        text: root.info?.text || root.info?.title || ""
        color: root.colour
        font: Tokens.font.label.small
    }
}
