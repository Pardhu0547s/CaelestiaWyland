// Tray icons. Caelestia shows them itself, but the AppIndicator extension, which comes with
// many distributions, is running first. It gives others no usable address for some of its
// icons, and its own are in the hidden top bar. So it hands them over while Caelestia runs.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {ExtensionState} from 'resource:///org/gnome/shell/misc/extensionUtils.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const NAME = 'org.kde.StatusNotifierWatcher';
const PATH = '/StatusNotifierWatcher';
const APP_INDICATORS = [
    'appindicatorsupport@rgcjonas.gmail.com', // also Fedora's package
    'ubuntu-appindicators@ubuntu.com',
];

// Like ":1.23/org/example/Tray". Kept for when Caelestia or this extension restarts.
const items = new Set();

export class Tray {
    constructor() {
        this._yielded = null;
        const bus = Gio.DBus.session;
        // Caelestia's own watcher always reports complete addresses.
        this._subscriptions = ['Registered', 'Unregistered'].map(what => bus.signal_subscribe(
            NAME, NAME, `StatusNotifierItem${what}`, PATH, null, Gio.DBusSignalFlags.NONE,
            (_bus, _sender, _path, _iface, _signal, args) => {
                const [item] = args.deepUnpack();
                if (what === 'Unregistered')
                    items.delete(item);
                else if (/^[^/]+\//.test(item))
                    items.add(item);
            }));
        this._watch = Gio.bus_watch_name(Gio.BusType.SESSION, NAME, Gio.BusNameWatcherFlags.NONE,
            (_bus, _name, owner) => this._onOwner(owner), null);
    }

    destroy() {
        Gio.bus_unwatch_name(this._watch);
        for (const id of this._subscriptions)
            Gio.DBus.session.signal_unsubscribe(id);
        const extension = this._yielded;
        this._yielded = null;
        // GNOME may have turned it off in the meantime, for example to lock the screen.
        if (extension && extension === this._appIndicators()) {
            extension._isEnabled = true;
            extension._maybeEnableAfterNameAvailable();
        }
    }

    _appIndicators() {
        return APP_INDICATORS.map(uuid => Main.extensionManager.lookup(uuid))
            .find(e => e?.state === ExtensionState.ACTIVE)?.stateObj;
    }

    _onOwner(owner) {
        if (owner === Gio.DBus.session.get_unique_name()) {
            this._takeOver();
            return;
        }
        // Programs do not always notice that there is a new watcher.
        for (const item of items) {
            Gio.DBus.session.call(NAME, PATH, NAME, 'RegisterStatusNotifierItem',
                new GLib.Variant('(s)', [item]), null, Gio.DBusCallFlags.NO_AUTO_START, 5000, null, null);
        }
    }

    /** Has the other extension release the name, which Caelestia is waiting for. */
    _takeOver() {
        const extension = this._appIndicators();
        const watcher = extension?._statusNotifierWatcher;
        if (!watcher?._items || typeof extension._maybeEnableAfterNameAvailable !== 'function')
            return;
        for (const indicator of watcher._items.values()) {
            const path = indicator._proxy?.g_object_path ?? indicator._proxy?.get_object_path?.();
            if (indicator.busName && path)
                items.add(`${indicator.busName}${path}`);
        }
        extension._isEnabled = false; // or it would take the name back at once
        extension._statusNotifierWatcher = null;
        this._yielded = extension;
        watcher.destroy();
    }
}
