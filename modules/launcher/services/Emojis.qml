pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.modules.launcher

Singleton {
    id: root

    property list<var> entries

    function load(): void {
        if (entries.length === 0)
            lister.running = true;
    }

    // Those with all words in the name come first
    function query(text: string): var {
        const words = text.slice(`${GlobalConfig.launcher.actionPrefix}emoji `.length).toLowerCase().split(/\s+/);
        const named = [];
        const others = [];
        for (const e of entries) {
            if (words.every(w => e.name.includes(w)))
                named.push(e);
            else if (words.every(w => e.name.includes(w) || e.desc.includes(w)))
                others.push(e);
            if (named.length === 100)
                break;
        }
        return [...named, ...others].slice(0, 100);
    }

    Process {
        id: lister

        command: ["caelestia", "emoji", "list"]
        stdout: StdioCollector {
            onStreamFinished: root.entries = text.split("\n").filter(l => l.includes(" ")).map(line => {
                const [name, words] = line.toLowerCase().split(" · ");
                const emoji = line.slice(0, line.indexOf(" "));
                return {
                    name,
                    desc: words ?? Tr.tr("Press Enter to copy"),
                    icon: "",
                    onClicked: list => {
                        list.screenState.launcher = false;
                        Quickshell.execDetached(["wl-copy", "--", emoji]);
                    }
                };
            })
        }
    }
}
