import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import qs.modules.nexus.common

PageBase {
    id: root

    title: Tr.tr("Animations")
    isSubPage: true

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        AnimationRow {
            first: true
            label: Tr.tr("Power menu animation")
            subtext: Tr.tr("Between the buttons to shut down and restart")
            path: GlobalConfig.paths.sessionGif.trim()
            defaultPath: "root:/assets/kurukuru.gif"
            onChosen: path => GlobalConfig.paths.sessionGif = path
        }

        AnimationRow {
            last: true
            label: Tr.tr("Music animation")
            subtext: Tr.tr("In the dashboard, moves with the music")
            path: GlobalConfig.paths.mediaGif.trim()
            defaultPath: "root:/assets/bongocat.gif"
            onChosen: path => GlobalConfig.paths.mediaGif = path
        }
    }
}
