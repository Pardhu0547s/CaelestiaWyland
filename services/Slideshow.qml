pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.Scheme
import Caelestia.State
import qs.utils

// Changes to a random wallpaper at every interval. All are shown once before one comes again.
// The settings are in slideshow.json
Singleton {
    id: root

    readonly property alias settings: adapter
    property string picked
    property int tried
    property list<string> damaged

    function save(name: string, value: var): void {
        adapter[name] = value;
        file.writeAdapter();
        restart();
    }

    function restart(): void {
        state.changed = Date.now();
        stateFile.writeAdapter();
    }

    // For choosing one by hand, in place of what is shown or previewed
    function random(): void {
        Wallpapers.reset();
        tried = 0;
        next();
    }

    function next(): void {
        if (!Wallpapers.committed) {
            if (Wallpapers.current !== picked)
                return; // The launcher is showing one to choose from
            Wallpapers.reset(); // The last one could not be used
        }
        const all = Wallpapers.model.entries.map(w => w.path).filter(p => p !== Wallpapers.current && !damaged.includes(p));
        if (all.length === 0)
            return;
        const seen = new Set(state.seen);
        let left = all.filter(p => !seen.has(p));
        if (left.length === 0) {
            state.seen = [];
            left = all;
        }
        picked = left[Math.floor(Math.random() * left.length)];
        state.seen = [...state.seen, picked];
        restart();
        tried++;
        if (/\.(mp4|mkv|webm|mov|avi|m4v)$/i.test(picked))
            show();
        else
            probe.source = Qt.url(`file://${picked.split("/").map(encodeURIComponent).join("/")}`);
    }

    function skip(): void {
        damaged.push(picked);
        probe.source = "";
        next();
    }

    function show(): void {
        tried = 0;
        probe.source = "";
        Wallpapers.setWallpaper(picked);
    }

    // Damaged pictures are passed over
    Image {
        id: probe

        asynchronous: true
        cache: false
        sourceSize.width: 64
        onStatusChanged: {
            if (status === Image.Ready)
                root.show();
            else if (status === Image.Error && root.tried < 20)
                Qt.callLater(root.skip);
        }
    }

    // Looks at the clock instead of waiting for the whole time, which goes on during suspend and after a restart
    Timer {
        running: adapter.enabled && adapter.minutes > 0 && !RuntimeState.gameMode
        repeat: true
        interval: Math.max(1000, Math.min(10000, adapter.minutes * 10000))
        onTriggered: {
            root.tried = 0;
            const passed = Date.now() - state.changed;
            if (state.changed === 0 || passed < 0)
                root.restart();
            else if (passed >= adapter.minutes * 60000)
                root.next();
        }
    }

    // One chosen by hand stays for the whole interval
    Connections {
        function onCurrentCommittedChanged(): void {
            if (Wallpapers.currentCommitted !== root.picked)
                root.restart();
        }

        target: Wallpapers
    }

    FileView {
        id: file

        path: `${Paths.config}/slideshow.json`
        printErrors: false
        blockLoading: true
        watchChanges: true
        onFileChanged: reload()

        JsonAdapter {
            id: adapter

            property bool enabled: false
            property real minutes: 30
        }
    }

    FileView {
        id: stateFile

        path: `${Paths.state}/slideshow.json`
        printErrors: false
        blockLoading: true

        JsonAdapter {
            id: state

            property real changed: 0
            property list<string> seen: []
        }
    }
}
