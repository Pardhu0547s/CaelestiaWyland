import QtQuick
import Quickshell

// Moves and resizes a window without a title bar: put it behind the content, and the edges come on top
Item {
    id: root

    required property FloatingWindow win
    property int edge: 6

    anchors.fill: parent

    MouseArea {
        property point start

        anchors.fill: parent
        onPressed: event => start = Qt.point(event.x, event.y)
        onPositionChanged: event => {
            if (pressed && Math.hypot(event.x - start.x, event.y - start.y) > 4)
                root.win.startSystemMove();
        }
        onDoubleClicked: root.win.maximized = !root.win.maximized
    }

    Repeater {
        parent: root.parent
        model: root.win.maximized ? [] : [Qt.TopEdge, Qt.BottomEdge, Qt.LeftEdge, Qt.RightEdge, Qt.TopEdge | Qt.LeftEdge, Qt.TopEdge | Qt.RightEdge, Qt.BottomEdge | Qt.LeftEdge, Qt.BottomEdge | Qt.RightEdge]

        MouseArea {
            required property int modelData
            readonly property bool atLeft: modelData & Qt.LeftEdge
            readonly property bool atRight: modelData & Qt.RightEdge
            readonly property bool atTop: modelData & Qt.TopEdge
            readonly property bool atBottom: modelData & Qt.BottomEdge
            readonly property bool corner: (atLeft || atRight) && (atTop || atBottom)
            readonly property int size: corner ? root.edge * 2 : root.edge

            z: corner ? 1001 : 1000
            x: atRight ? root.width - width : 0
            y: atBottom ? root.height - height : 0
            width: atLeft || atRight ? size : root.width
            height: atTop || atBottom ? size : root.height
            cursorShape: !corner ? (atLeft || atRight ? Qt.SizeHorCursor : Qt.SizeVerCursor) : atLeft === atTop ? Qt.SizeFDiagCursor : Qt.SizeBDiagCursor
            onPressed: root.win.startSystemResize(modelData)
        }
    }
}
