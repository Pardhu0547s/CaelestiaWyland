pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Models
import Caelestia.Scheme
import qs.components
import qs.components.controls
import qs.components.filedialog
import qs.utils

// Shows an animation and lets the user choose another picture for it
ConnectedRect {
    id: root

    property alias label: label.text
    property string subtext
    property string path
    property string defaultPath
    readonly property bool missing: path && preview.status === AnimatedImage.Error

    signal chosen(path: string)

    Layout.fillWidth: true
    implicitHeight: layout.implicitHeight + Tokens.padding.largeIncreased * 2

    FileDialog {
        id: dialog

        title: Tr.tr("Select a GIF or picture")
        filters: FileSystemModel.Images
        onAccepted: path => root.chosen(path)
    }

    RowLayout {
        id: layout

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.margins: Tokens.padding.largeIncreased
        spacing: Tokens.spacing.large

        StyledRect {
            implicitWidth: 110
            implicitHeight: 110
            radius: Tokens.rounding.large
            color: Colours.layer(Colours.palette.surfaceContainerHigh, 2)

            AnimatedImage {
                id: preview

                anchors.fill: parent
                anchors.margins: Tokens.padding.small
                asynchronous: true
                playing: visible
                source: Paths.imageUrl(root.path)
                fillMode: AnimatedImage.PreserveAspectFit
            }

            MaterialIcon {
                anchors.centerIn: parent
                visible: !root.path || root.missing
                text: root.missing ? "broken_image" : "hide_image"
                color: Colours.palette.onSurfaceVariant
                fontStyle: Tokens.font.icon.large
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0

            StyledText {
                id: label

                Layout.fillWidth: true
                font: Tokens.font.body.small
                elide: Text.ElideRight
            }

            StyledText {
                Layout.fillWidth: true
                text: root.subtext
                color: Colours.palette.onSurfaceVariant
                font: Tokens.font.label.small
                elide: Text.ElideRight
            }

            StyledText {
                Layout.fillWidth: true
                text: {
                    if (!root.path)
                        return Tr.tr("Nothing is shown");
                    if (root.missing)
                        return Tr.tr("This file can't be shown");
                    return root.path === root.defaultPath ? Tr.tr("Caelestia's own") : Paths.shortenHome(root.path);
                }
                color: root.missing ? Colours.palette.error : Colours.palette.onSurfaceVariant
                font: Tokens.font.label.small
                elide: Text.ElideMiddle
            }

            RowLayout {
                Layout.topMargin: Tokens.spacing.medium
                spacing: Tokens.spacing.small

                IconTextButton {
                    icon: "folder_open"
                    text: Tr.tr("Choose")
                    isRound: true
                    onClicked: dialog.open()
                }

                IconTextButton {
                    icon: "undo"
                    text: Tr.tr("Default")
                    type: IconTextButton.Tonal
                    isRound: true
                    disabled: root.path === root.defaultPath
                    onClicked: root.chosen(root.defaultPath)
                }

                IconTextButton {
                    icon: "hide_image"
                    text: Tr.tr("None")
                    type: IconTextButton.Tonal
                    isRound: true
                    disabled: !root.path
                    onClicked: root.chosen("")
                }
            }
        }
    }
}
