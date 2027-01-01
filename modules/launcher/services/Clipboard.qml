pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.modules.launcher

// Clipboard history, which the GNOME extension records with cliphist
Singleton {
    id: root

    property list<var> entries

    function reload(): void {
        lister.running = true;
    }

    function query(text: string): var {
        const search = text.slice(`${GlobalConfig.launcher.actionPrefix}clip `.length).trim().toLowerCase();
        return entries.filter(e => e.name.toLowerCase().includes(search)).slice(0, 100);
    }

    Process {
        id: lister

        command: ["cliphist", "list"]
        stdout: StdioCollector {
            onStreamFinished: root.entries = text.split("\n").filter(l => l.includes("\t")).map(line => {
                const tab = line.indexOf("\t");
                const id = line.slice(0, tab);
                const content = line.slice(tab + 1);
                const image = content.match(/^\[\[ binary data (.+) (\w+) (\d+x\d+) \]\]$/);
                return {
                    name: image ? Tr.tr("Image, %1").arg(image[3]) : content,
                    desc: image ? `${image[2].toUpperCase()}, ${image[1]}` : Tr.tr("Text"),
                    icon: image ? "image" : "notes",
                    onClicked: list => {
                        list.screenState.launcher = false;
                        const type = image ? `image/${image[2].toLowerCase()}` : "text/plain;charset=utf-8";
                        Quickshell.execDetached(["caelestia", "clipboard", "copy", id, type]);
                    }
                };
            })
        }
    }
}
