pragma ComponentBehavior: Bound

import QtQuick

// Digits that all take the same space, so that nothing moves or changes its size with the time
Row {
    id: root

    property string text
    property alias font: metrics.font
    property color color
    property int style: Text.Normal
    property color styleColor

    readonly property real cell: {
        metrics.font; // The widths follow from it
        return Math.ceil(Math.max(...Array.from("0123456789" + text, c => metrics.advanceWidth(c))));
    }

    FontMetrics {
        id: metrics
    }

    Repeater {
        model: root.text.length

        StyledText {
            required property int index

            width: root.cell
            horizontalAlignment: Text.AlignHCenter
            text: root.text.charAt(index)
            font: root.font
            color: root.color
            style: root.style
            styleColor: root.styleColor
        }
    }
}
