pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Scheme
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
    // Without the darkest and brightest quarter
    property real darker: 0
    property real lowest: 0
    property real highest: 0
    property real brighter: 0
    readonly property var range: withWaves(darkest, brightest)
    readonly property var most: withWaves(darker, brighter)
    // Neither dark nor bright text can be read on all of it, so the letters get a thin edge.
    // Bright ones look better unless nearly all of it is bright
    readonly property bool mixed: !bgEnabled && (extremes[0] + 0.05) / 0.05 < 4.5 && 1.05 / (extremes[1] + 0.05) < 4.5
    readonly property var extremes: withWaves(lowest, highest)
    readonly property color edge: fromLch(onBright ? 0.97 : 0.2, 0.07, toLch(Colours.palette.primary)[2])
    // Dark text where most of the wallpaper behind it is bright, and bright text elsewhere
    readonly property bool onBright: (bgEnabled ? light : mixed ? darker > 0.42 : (most[0] + 0.05) / 0.05 > 1.05 / (most[1] + 0.05)) !== invertColors
    readonly property bool useContainers: light !== onBright
    readonly property color safePrimary: readable(useContainers ? Colours.palette.primaryContainer : Colours.palette.primary)
    // The secondary colour of the theme is nearly grey
    readonly property color safeSecondary: readable(useContainers ? Colours.palette.tertiaryContainer : Colours.palette.tertiary)
    readonly property color safeTertiary: readable(useContainers ? Colours.palette.secondaryContainer : Colours.palette.secondary)

    function linear(v: real): real {
        return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    }

    function luminance(c: color): real {
        return 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b);
    }

    // The sound waves move behind the clock as well
    function withWaves(low: real, high: real): var {
        if (bgEnabled)
            return [luminance(Colours.palette.surface), luminance(Colours.palette.surface)];
        const wave = waves ? [Colours.palette.primary, Colours.palette.inversePrimary].map(c => 0.7 * luminance(c)) : [];
        return [Math.min(low, ...wave.map(w => w + 0.3 * low)), Math.max(high, ...wave.map(w => w + 0.3 * high))];
    }

    // With the part behind the clock that is closest to the colour, and below 1 on the wrong side of it
    function contrast(c: color): real {
        return onBright ? (range[0] + 0.05) / (luminance(c) + 0.05) : (luminance(c) + 0.05) / (range[1] + 0.05);
    }

    // Lightness, colourfulness and hue as the eye sees them (OKLCH)
    function toLch(c: color): var {
        const [r, g, b] = [c.r, c.g, c.b].map(linear);
        const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
        const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
        const n = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
        const u = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * n;
        const v = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * n;
        return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * n, Math.hypot(u, v), Math.atan2(v, u)];
    }

    // With less colour if the screen cannot show that much at this lightness
    function fromLch(light: real, chroma: real, hue: real): color {
        for (let c = chroma; ; c = Math.max(0, c - 0.005)) {
            const u = c * Math.cos(hue);
            const v = c * Math.sin(hue);
            const l = Math.pow(light + 0.3963377774 * u + 0.2158037573 * v, 3);
            const m = Math.pow(light - 0.1055613458 * u - 0.0638541728 * v, 3);
            const n = Math.pow(light - 0.0894841775 * u - 1.291485548 * v, 3);
            const rgb = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * n, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * n, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * n];
            if (c === 0 || rgb.every(x => x > -0.001 && x < 1.001)) {
                const [r, g, b] = rgb.map(x => Math.max(0, Math.min(1, x <= 0.0031308 ? x * 12.92 : 1.055 * Math.pow(x, 1 / 2.4) - 0.055)));
                return Qt.rgba(r, g, b, 1);
            }
        }
    }

    // The colour of the theme, as much brighter or darker as it takes, but never black or white
    function readable(c: color): color {
        let [light, chroma, hue] = toLch(c);
        // Near the main colour, as the others can be foreign to the wallpaper
        const main = toLch(Colours.palette.primary)[2];
        const turn = Math.atan2(Math.sin(hue - main), Math.cos(hue - main));
        hue = main + Math.max(-0.6, Math.min(0.6, turn));
        // A wallpaper without colours has a grey theme
        const grey = chroma <= 0.012;
        if (!grey)
            chroma = Math.max(chroma, 0.12);
        const end = onBright ? (grey ? 0.15 : 0.27) : (grey ? 0.98 : 0.93);
        light = onBright ? Math.max(end, Math.min(light, 0.5)) : Math.min(end, Math.max(light, 0.75));
        let res = fromLch(light, chroma, hue);
        while (light !== end && contrast(res) < 4.5) {
            light = onBright ? Math.max(end, light - 0.02) : Math.min(end, light + 0.02);
            res = fromLch(light, chroma, hue);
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
                    root.lowest = 0;
                    root.highest = 1;
                    root.darker = 0;
                    root.brighter = 1;
                }
                return;
            }
            found.sort((a, b) => a - b);
            // A few stray pixels do not matter
            root.darkest = found[Math.floor(found.length * 0.15)];
            root.brightest = found[Math.floor(found.length * 0.85)];
            root.lowest = found[Math.floor(found.length * 0.05)];
            root.highest = found[Math.floor(found.length * 0.95)];
            root.darker = found[Math.floor(found.length * 0.25)];
            root.brighter = found[Math.floor(found.length * 0.75)];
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

    Timer {
        running: root.visible && PersistentState.wallpaperPlaying && /\.(gif|apng|mp4|mkv|webm|mov|avi|m4v)$/i.test(Wallpapers.current)
        repeat: true
        interval: 3000
        onTriggered: root.look()
    }

    // Wallpapers can move
    Connections {
        function onMinuteStrChanged(): void {
            root.look();
        }

        target: Time
    }

    implicitWidth: layout.implicitWidth + (Tokens.padding.large * 4 * root.clockScale)
    implicitHeight: layout.implicitHeight + (Tokens.padding.extraLargeIncreased * root.clockScale)

    Item {
        id: clockContainer

        anchors.fill: parent

        layer.enabled: Config.background.desktopClock.shadow.enabled
        layer.effect: MultiEffect {
            shadowEnabled: true
            shadowColor: root.mixed ? root.edge : root.onBright ? "white" : "black"
            shadowOpacity: root.mixed ? 1 : Config.background.desktopClock.shadow.opacity
            shadowBlur: root.mixed ? 0.12 : Config.background.desktopClock.shadow.blur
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

                Digits {
                    text: Time.hourStr
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).weight(Font.Bold).build()
                    color: root.safePrimary
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
                }

                StyledText {
                    text: ":"
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).build()
                    color: root.safeTertiary
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
                    opacity: 0.8
                    Layout.topMargin: -Tokens.padding.large * 1.5 * root.clockScale
                }

                Digits {
                    text: Time.minuteStr
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * 3 * root.clockScale).weight(Font.Bold).build()
                    color: root.safeSecondary
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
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
                        style: root.mixed ? Text.Outline : Text.Normal
                        styleColor: root.edge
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
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
                }

                StyledText {
                    text: Time.format("dd")
                    font: Tokens.font.clock.size(Tokens.font.headline.medium.pointSize * root.clockScale).letterSpacing(2).weight(Font.Medium).build()
                    color: root.safePrimary
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
                }

                StyledText {
                    text: Time.format("dddd")
                    font: Tokens.font.clock.size(Tokens.font.body.large.pointSize * root.clockScale).letterSpacing(2).build()
                    color: root.safeSecondary
                    style: root.mixed ? Text.Outline : Text.Normal
                    styleColor: root.edge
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
