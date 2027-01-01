pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
import Caelestia.Services
import Caelestia.State
import qs.components
import qs.services

Item {
    id: root

    required property Item wallpaper
    required property Item picture // without the sound waves
    required property bool waves
    required property real absX
    required property real absY

    property real clockScale: Config.background.desktopClock.scale
    readonly property bool bgEnabled: Config.background.desktopClock.background.enabled
    readonly property bool blurEnabled: bgEnabled && Config.background.desktopClock.background.blur && !RuntimeState.gameMode
    readonly property bool invertColors: Config.background.desktopClock.invertColors
    readonly property bool light: Colours.mode === ColoursImpl.Light
    // How bright the darkest and brightest parts behind the clock are, from 0 to 1
    property real darkest: 0
    property real brightest: 0
    readonly property var range: {
        if (bgEnabled)
            return [luminance(Colours.palette.surface), luminance(Colours.palette.surface)];
        // The sound waves move behind the clock as well
        const wave = waves ? [Colours.palette.primary, Colours.palette.inversePrimary].map(c => 0.7 * luminance(c)) : [];
        return [Math.min(darkest, ...wave.map(w => w + 0.3 * darkest)), Math.max(brightest, ...wave.map(w => w + 0.3 * brightest))];
    }
    // Dark text where that is easier to read, and bright text elsewhere
    readonly property bool onBright: ((range[0] + 0.05) / 0.05 > 1.05 / (range[1] + 0.05)) !== invertColors
    readonly property bool useContainers: light !== onBright
    readonly property color shadeColour: light === onBright ? Colours.palette.surface : Colours.palette.inverseSurface
    // Only where the wallpaper has both bright and dark parts, which no colour suits
    readonly property real shade: {
        if (bgEnabled)
            return 0;
        let a = 0;
        while (a < 0.85 && contrast(onBright ? Qt.color("black") : Qt.color("white"), a) < 7)
            a += 0.05;
        return a;
    }
    readonly property color safePrimary: readable(useContainers ? Colours.palette.primaryContainer : Colours.palette.primary)
    readonly property color safeSecondary: readable(useContainers ? Colours.palette.secondaryContainer : Colours.palette.secondary)
    readonly property color safeTertiary: readable(useContainers ? Colours.palette.tertiaryContainer : Colours.palette.tertiary)

    function linear(v: real): real {
        return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    }

    function luminance(c: color): real {
        return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    }

    // With the part behind the clock that is closest to the colour, under a shade this strong
    function contrast(c: color, strength: real): real {
        const l = onBright ? range[0] : range[1];
        const grey = l <= 0.0031308 ? l * 12.92 : 1.055 * Math.pow(l, 1 / 2.4) - 0.055;
        const mix = v => v * strength + grey * (1 - strength);
        const back = luminance(Qt.rgba(mix(shadeColour.r), mix(shadeColour.g), mix(shadeColour.b), 1));
        const text = luminance(c);
        return (Math.max(text, back) + 0.05) / (Math.min(text, back) + 0.05);
    }

    // The colour of the theme, as much brighter or darker as it takes
    function readable(c: color): color {
        const end = onBright ? 0 : 1;
        let t = 0;
        let res = c;
        while (t < 1 && contrast(res, shade) < (onBright && shade === 0 ? 7 : 5.5)) {
            t = Math.min(1, t + 0.05);
            res = Qt.rgba(c.r + (end - c.r) * t, c.g + (end - c.g) * t, c.b + (end - c.b) * t, 1);
        }
        return res;
    }

    function look(): void {
        if (bgEnabled || width < 1 || height < 1 || !visible)
            return;
        behind.scheduleUpdate();
        behind.grabToImage(result => {
            if (pixels.grab)
                pixels.unloadImage(pixels.grab.url);
            pixels.grab = result;
            pixels.loadImage(result.url);
            if (pixels.isImageLoaded(result.url))
                pixels.requestPaint();
        }, Qt.size(pixels.width, pixels.height));
    }

    function lookSoon(): void {
        settled.looks = 0;
        settled.interval = 700;
        settled.restart();
    }

    onAbsXChanged: lookSoon()
    onAbsYChanged: lookSoon()
    onWidthChanged: lookSoon()
    onBgEnabledChanged: lookSoon()

    Canvas {
        id: pixels

        property var grab

        width: 64
        height: 32
        z: -1
        opacity: 0
        renderStrategy: Canvas.Immediate
        onImageLoaded: requestPaint()
        onPaint: {
            if (!grab || !isImageLoaded(grab.url))
                return;
            const ctx = getContext("2d");
            ctx.clearRect(0, 0, width, height);
            ctx.drawImage(grab.url, 0, 0, width, height);
            const data = ctx.getImageData(0, 0, width, height).data;
            const found = [];
            for (let i = 0; i < data.length; i += 4) {
                if (data[i + 3] > 250)
                    found.push(root.luminance(Qt.rgba(data[i] / 255, data[i + 1] / 255, data[i + 2] / 255, 1)));
            }
            if (found.length < data.length / 8) {
                // Not loaded yet, or drawn by something else, which can have any colour
                if (!Config.background.wallpaperEnabled) {
                    root.darkest = 0;
                    root.brightest = 1;
                }
                return;
            }
            found.sort((a, b) => a - b);
            // A few stray pixels do not matter
            root.darkest = found[Math.floor(found.length * 0.08)];
            root.brightest = found[Math.floor(found.length * 0.92)];
        }
    }

    ShaderEffectSource {
        id: behind

        width: root.width
        height: root.height
        z: -1
        opacity: 0
        live: false
        sourceItem: root.picture
        sourceRect: Qt.rect(root.absX, root.absY, root.width, root.height)
    }

    // A new wallpaper takes a while to load and to fade in, so look again a few times
    Timer {
        id: settled

        property int looks

        running: true
        interval: 700
        onTriggered: {
            root.look();
            if (++looks < 5) {
                interval *= 2;
                restart();
            }
        }
    }

    Connections {
        function onCurrentChanged(): void {
            root.lookSoon();
        }

        target: Wallpapers
    }

    // Wallpapers can move
    Connections {
        function onMinuteStrChanged(): void {
            root.look();
        }

        target: Time
    }

    // Soft at its edges
    Item {
        anchors.fill: parent
        anchors.margins: -80
        opacity: root.shade
        visible: opacity > 0
        layer.enabled: visible
        layer.effect: MultiEffect {
            blurEnabled: true
            blur: 1
            blurMax: 64
            blurMultiplier: 0.5
            autoPaddingEnabled: false
        }

        Rectangle {
            anchors.fill: parent
            anchors.margins: 72
            radius: Tokens.rounding.extraLarge
            color: root.shadeColour

            Behavior on color {
                CAnim {}
            }
        }

        Behavior on opacity {
            Anim {
                type: Anim.DefaultEffects
            }
        }
    }

    implicitWidth: layout.implicitWidth + (Tokens.padding.large * 4 * root.clockScale)
    implicitHeight: layout.implicitHeight + (Tokens.padding.extraLargeIncreased * root.clockScale)

    Item {
        id: clockContainer

        anchors.fill: parent

        layer.enabled: Config.background.desktopClock.shadow.enabled
        layer.effect: MultiEffect {
            shadowEnabled: true
            shadowColor: root.onBright ? "white" : "black"
            shadowOpacity: Config.background.desktopClock.shadow.opacity
            shadowBlur: Config.background.desktopClock.shadow.blur
        }

        Loader {
            asynchronous: true
            anchors.fill: parent
            active: root.blurEnabled

            sourceComponent: MultiEffect {
                source: ShaderEffectSource {
                    sourceItem: root.wallpaper
                    sourceRect: Qt.rect(root.absX, root.absY, root.width, root.height)
                }
                maskSource: backgroundPlate
                maskEnabled: true
                blurEnabled: true
                blur: 1
                blurMax: 64
                autoPaddingEnabled: false
            }
        }

        StyledRect {
            id: backgroundPlate

            visible: root.bgEnabled
            anchors.fill: parent
            radius: Tokens.rounding.extraLarge * root.clockScale
            opacity: Config.background.desktopClock.background.opacity
            color: Colours.palette.surface

            layer.enabled: root.blurEnabled
        }

        RowLayout {
            id: layout

            anchors.centerIn: parent
            spacing: Tokens.spacing.large * root.clockScale

            RowLayout {
                spacing: Tokens.spacing.small

                StyledText {
                    text: Time.hourStr
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).weight(Font.Bold).build()
                    color: root.safePrimary
                }

                StyledText {
                    text: ":"
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).build()
                    color: root.safeTertiary
                    opacity: 0.8
                    Layout.topMargin: -Tokens.padding.large * 1.5 * root.clockScale
                }

                StyledText {
                    text: Time.minuteStr
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).weight(Font.Bold).build()
                    color: root.safeSecondary
                }

                Loader {
                    asynchronous: true
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: Tokens.padding.large * 1.4 * root.clockScale

                    active: Units.twelveHourClock
                    visible: active

                    sourceComponent: StyledText {
                        text: Time.amPmStr
                        font: Tokens.font.clock.size(Tokens.font.title.medium.pointSize * root.clockScale).build()
                        color: root.safeSecondary
                    }
                }
            }

            StyledRect {
                Layout.fillHeight: true
                Layout.preferredWidth: 4 * root.clockScale
                Layout.topMargin: Tokens.spacing.large * root.clockScale
                Layout.bottomMargin: Tokens.spacing.large * root.clockScale
                radius: Tokens.rounding.full
                color: root.safePrimary
                opacity: 0.8
            }

            ColumnLayout {
                spacing: 0

                StyledText {
                    text: Time.format("MMMM").toUpperCase()
                    font: Tokens.font.clock.size(Tokens.font.title.medium.pointSize * root.clockScale).letterSpacing(4).weight(Font.Bold).build()
                    color: root.safeSecondary
                }

                StyledText {
                    text: Time.format("dd")
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * root.clockScale).letterSpacing(2).weight(Font.Medium).build()
                    color: root.safePrimary
                }

                StyledText {
                    text: Time.format("dddd")
                    font: Tokens.font.clock.size(Tokens.font.body.large.pointSize * root.clockScale).letterSpacing(2).build()
                    color: root.safeSecondary
                }
            }
        }
    }

    Behavior on clockScale {
        Anim {}
    }

    Behavior on implicitWidth {
        Anim {
            type: Anim.StandardSmall
        }
    }
}
