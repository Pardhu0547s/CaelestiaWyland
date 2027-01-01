pragma Singleton

import QtQuick
import Quickshell
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import qs.components
import qs.modules.nexus

Singleton {
    id: root

    function create(parent: Item, props: var): void {
        nexusComp.createObject(parent ?? dummy, props);
    }

    QtObject {
        id: dummy
    }

    Component {
        id: nexusComp

        FloatingWindow {
            id: win

            color: "transparent"
            surfaceFormat.opaque: false

            onVisibleChanged: {
                if (!visible)
                    destroy();
            }

            implicitWidth: nexus.implicitWidth
            implicitHeight: nexus.implicitHeight

            minimumSize.width: contentItem.Tokens.sizes.nexus.minWidth
            minimumSize.height: contentItem.Tokens.sizes.nexus.minHeight

            contentItem.Config.screen: screen.name
            contentItem.Tokens.screen: screen.name

            title: Tr.tr("Nexus — %1").arg(PageRegistry.pages[nexus.nState.currentPageIdx].label)

            ClipRect {
                anchors.fill: parent
                radius: win.maximized ? 0 : Tokens.rounding.large

                StyledRect {
                    anchors.fill: parent
                    color: Colours.tPalette.surface
                }

                WindowFrame {
                    win: win
                }

                Nexus {
                    id: nexus

                    anchors.fill: parent
                    nState.screen: win.screen
                    nState.isWindow: true
                    nState.onMoveWindow: win.startSystemMove()
                    onClose: win.destroy()
                }
            }
        }
    }
}
