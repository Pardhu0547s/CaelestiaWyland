pragma Singleton

import QtQuick
import QtCore
import Quickshell
import Caelestia

Singleton {
    id: root

    readonly property string home: Quickshell.env("HOME")

    readonly property string state: `${Quickshell.env("XDG_STATE_HOME") || `${home}/.local/state`}/caelestia`
    readonly property string cache: `${Quickshell.env("XDG_CACHE_HOME") || `${home}/.cache`}/caelestia`
    readonly property string config: `${Quickshell.env("XDG_CONFIG_HOME") || `${home}/.config`}/caelestia`

    function toLocalFile(path: url): string {
        path = Qt.resolvedUrl(path);
        return path.toString() ? CUtils.toLocalFile(path) : "";
    }

    function absolutePath(path: string): string {
        return toLocalFile(path.replace(/~|(\$({?)HOME(}?))+/, home));
    }

    // Names can contain characters that mean something else in an address, such as #
    function imageUrl(path: string): string {
        const full = path.trim().replace(/^(~|\$HOME|\$\{HOME\})(?=\/)/, home);
        const local = full.startsWith("/") ? full : absolutePath(full);
        return local.startsWith("/") ? `file://${local.split("/").map(encodeURIComponent).join("/")}` : local;
    }

    function shortenHome(path: string): string {
        return path.replace(home, "~");
    }

    function location(location: int): string {
        return toLocalFile(StandardPaths.writableLocation(location));
    }
}
