pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.services
import qs.utils
import qs.modules.nexus.common

// GNOME owns the screens: this shows them, and has what does not need its own settings app
PageBase {
    id: root

    readonly property string schema: "org.gnome.settings-daemon.plugins.color"
    readonly property int warmest: 1700
    readonly property int coolest: 4700
    property bool nightLight
    property bool scheduled
    property int temperature: 2700

    function set(key: string, value: string): void {
        Quickshell.execDetached(["gsettings", "set", root.schema, key, value]);
    }

    title: Tr.tr("Display")

    ColumnLayout {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        width: root.cappedWidth
        spacing: Tokens.spacing.extraSmall / 2

        Process {
            running: true
            command: ["sh", "-c", `gsettings list-recursively ${root.schema}; exec gsettings monitor ${root.schema}`]
            stdout: SplitParser {
                onRead: line => {
                    const found = line.match(/(night-light-[a-z-]+):? (?:uint32 )?(.*)$/);
                    if (found?.[1] === "night-light-enabled")
                        root.nightLight = found[2] === "true";
                    else if (found?.[1] === "night-light-schedule-automatic")
                        root.scheduled = found[2] === "true";
                    else if (found?.[1] === "night-light-temperature")
                        root.temperature = Number(found[2]);
                }
            }
        }

        SectionHeader {
            first: true
            text: Tr.tr("Brightness")
        }

        Repeater {
            id: screens

            model: Brightness.monitors

            SliderRow {
                required property var modelData
                required property int index

                first: index === 0
                last: index === screens.count - 1
                icon: "brightness_6"
                label: `${modelData.modelData.name} (${modelData.modelData.width}×${modelData.modelData.height})`
                value: modelData.brightness
                valueLabel: Strings.percentOne(value)
                onMoved: v => modelData.setBrightness(v)
            }
        }

        SectionHeader {
            text: Tr.tr("Night light")
        }

        ToggleRow {
            first: true
            text: Tr.tr("Night light")
            subtext: Tr.tr("Warmer colours in the evening are easier on the eyes")
            source: root.nightLight
            onToggled: root.set("night-light-enabled", checked)
        }

        ToggleRow {
            text: Tr.tr("From sunset to sunrise")
            subtext: Tr.tr("Otherwise at the times set in GNOME's settings")
            source: root.scheduled
            disabled: !root.nightLight
            onToggled: root.set("night-light-schedule-automatic", checked)
        }

        SliderRow {
            last: true
            icon: "thermostat"
            label: Tr.tr("Warmth")
            enabled: root.nightLight
            value: (root.coolest - root.temperature) / (root.coolest - root.warmest)
            valueLabel: `${root.temperature} K`
            onMoved: v => {
                root.temperature = Math.round(root.coolest - v * (root.coolest - root.warmest));
                root.set("night-light-temperature", root.temperature);
            }
        }

        SectionHeader {
            text: Tr.tr("GNOME's settings")
        }

        NavRow {
            first: true
            icon: "monitor"
            text: Tr.tr("Resolution, scale and arrangement")
            onClicked: Quickshell.execDetached(["gnome-control-center", "display"])
        }

        NavRow {
            last: true
            icon: "battery_profile"
            text: Tr.tr("Screen blank and automatic suspend")
            onClicked: Quickshell.execDetached(["gnome-control-center", "power"])
        }
    }
}
