pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import qs.components
import qs.modules.nexus.common

PageBase {
    id: root

    title: Tr.tr("Colours")
    isSubPage: true

    function pretty(name: string): string {
        return name.charAt(0).toUpperCase() + name.slice(1);
    }

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        ToggleRow {
            first: true
            last: true
            text: Tr.tr("Dark theme")
            source: Colours.mode === ColoursImpl.Dark
            onToggled: Colours.setMode(checked ? ColoursImpl.Dark : ColoursImpl.Light)
        }

        Repeater {
            model: Colours.schemes

            ColumnLayout {
                id: scheme

                required property var modelData

                Layout.fillWidth: true
                spacing: Tokens.spacing.extraSmall / 2

                SectionHeader {
                    text: scheme.modelData.name === "dynamic" ? Tr.tr("Dynamic (from the wallpaper)") : root.pretty(scheme.modelData.name)
                }

                Repeater {
                    id: flavours

                    model: scheme.modelData.flavours

                    ConnectedRect {
                        id: row

                        required property var modelData
                        required property int index

                        readonly property bool current: scheme.modelData.name === Colours.scheme && modelData.flavour === Colours.flavour

                        Layout.fillWidth: true
                        implicitHeight: content.implicitHeight + Tokens.padding.medium * 2
                        first: index === 0
                        last: index === flavours.count - 1

                        SchemeOpener {
                            id: opener

                            name: scheme.modelData.name
                            flavour: row.modelData.flavour
                            mode: row.modelData.modes.includes(Colours.mode) ? Colours.mode : row.modelData.modes[0]
                        }

                        StateLayer {
                            onClicked: Colours.setScheme(scheme.modelData.name, row.modelData.flavour)
                        }

                        RowLayout {
                            id: content

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.leftMargin: Tokens.padding.largeIncreased
                            anchors.rightMargin: Tokens.padding.largeIncreased
                            spacing: Tokens.spacing.medium

                            StyledText {
                                Layout.fillWidth: true
                                text: root.pretty(row.modelData.flavour)
                                font: Tokens.font.body.small
                                elide: Text.ElideRight
                            }

                            MaterialIcon {
                                visible: row.current
                                text: "check"
                                color: Colours.palette.primary
                                fontStyle: Tokens.font.icon.medium
                            }

                            Row {
                                spacing: Tokens.spacing.extraSmall

                                Repeater {
                                    model: [opener.palette.surface, opener.palette.primary, opener.palette.secondary, opener.palette.tertiary]

                                    StyledRect {
                                        required property color modelData

                                        implicitWidth: Tokens.padding.extraLarge
                                        implicitHeight: implicitWidth
                                        radius: Tokens.rounding.full
                                        color: modelData
                                        border.width: 1
                                        border.color: Qt.alpha(Colours.palette.outline, 0.4)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
