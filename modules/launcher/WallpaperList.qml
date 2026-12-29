pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Caelestia.Config
import Caelestia.Scheme
import qs.components
import qs.components.controls
import qs.modules.launcher.items
import qs.modules.launcher.services

PathView {
    id: root

    required property SearchBar search
    required property var screenState
    required property var panels
    required property var content

    readonly property int itemWidth: Tokens.sizes.launcher.wallpaperWidth * 0.8 + Tokens.padding.medium * 2

    readonly property int numItems: {
        const screen = (QsWindow.window as QsWindow)?.screen;
        if (!screen)
            return 0;

        // Screen width - 4x outer rounding - 2x max side thickness (cause centered)
        const barMargins = Math.max(Config.border.thickness, panels.bar.implicitWidth);
        let outerMargins = 0;
        if (panels.popouts.hasCurrent && panels.popouts.currentCenter + panels.popouts.nonAnimHeight / 2 > screen.height - content.implicitHeight - Config.border.thickness * 2)
            outerMargins = panels.popouts.nonAnimWidth;
        if (panels.utilities.shouldBeActive && panels.utilities.implicitWidth > outerMargins)
            outerMargins = panels.utilities.implicitWidth;
        const maxWidth = screen.width - Config.border.rounding * 4 - (barMargins + outerMargins) * 2;

        if (maxWidth <= 0)
            return 0;

        const maxItemsOnScreen = Math.floor(maxWidth / itemWidth);
        const visible = Math.min(maxItemsOnScreen, Config.launcher.maxWallpapers, count);

        if (visible === 2)
            return 1;
        if (visible > 1 && visible % 2 === 0)
            return visible - 1;
        return visible;
    }

    model: ScriptModel {
        id: scriptModel

        readonly property string search: root.search.text.split(" ").slice(1).join(" ")

        values: WallpaperSearch.query(search)
        onValuesChanged: root.currentIndex = search ? 0 : values.findIndex(w => w.path === Wallpapers.currentCommitted)
    }

    Component.onCompleted: currentIndex = Wallpapers.model.entries.findIndex(w => w.path === Wallpapers.currentCommitted)
    Component.onDestruction: {
        Wallpapers.reset();
        Colours.reset();
    }

    onCurrentItemChanged: {
        if (currentItem)
            Wallpapers.setWallpaper((currentItem as WallpaperItem).modelData.path, false);
    }

    implicitWidth: Math.min(numItems, count) * itemWidth
    pathItemCount: numItems
    cacheItemCount: 4

    snapMode: PathView.SnapToItem
    preferredHighlightBegin: 0.5
    preferredHighlightEnd: 0.5
    highlightRangeMode: PathView.StrictlyEnforceRange

    delegate: WallpaperItem {
        screenState: root.screenState
    }

    path: Path {
        startY: root.height / 2

        PathAttribute {
            name: "z"
            value: 0
        }
        PathLine {
            x: root.width / 2
            relativeY: 0
        }
        PathAttribute {
            name: "z"
            value: 1
        }
        PathLine {
            x: root.width
            relativeY: 0
        }
    }

    // Above the wallpapers. Clicks and hovering go through.
    MouseArea {
        property real scrolled

        anchors.fill: parent
        z: 2
        acceptedButtons: Qt.NoButton

        onWheel: event => {
            const {x, y} = event.angleDelta;
            const delta = Math.abs(x) > Math.abs(y) ? x : y;
            if (!delta)
                return;
            // A wheel sends 120 for each notch, a touchpad many steps of any size. Qt calls both touchpads.
            const step = delta % 120 ? 480 : 120;
            if (Math.sign(delta) !== Math.sign(scrolled))
                scrolled = 0;
            scrolled += delta;
            for (; scrolled >= step; scrolled -= step)
                root.decrementCurrentIndex();
            for (; scrolled <= -step; scrolled += step)
                root.incrementCurrentIndex();
        }
    }

    MouseArea {
        id: scrollBar

        function goTo(x: real): void {
            const position = (x - handle.width / 2) / (width - handle.width);
            root.currentIndex = Math.round(Math.max(0, Math.min(1, position)) * (root.count - 1));
        }

        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        z: 3
        width: parent.width / 2
        height: Tokens.padding.medium
        visible: root.count > root.numItems
        hoverEnabled: true
        preventStealing: true

        onPressed: event => goTo(event.x)
        onPositionChanged: event => {
            if (pressed)
                goTo(event.x);
        }

        StyledRect {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: handle.verticalCenter
            height: handle.height
            radius: height / 2
            color: Colours.palette.onSurface
            opacity: 0.1
        }

        StyledRect {
            id: handle

            anchors.bottom: parent.bottom
            x: root.count > 1 ? (parent.width - width) * Math.max(0, root.currentIndex) / (root.count - 1) : 0
            width: Math.max(parent.width * root.numItems / Math.max(1, root.count), 32)
            height: scrollBar.containsMouse || scrollBar.pressed ? 6 : 4
            radius: height / 2
            color: Colours.palette.primary

            Behavior on x {
                enabled: !scrollBar.pressed

                Anim {}
            }

            Behavior on height {
                Anim {}
            }
        }
    }
}
