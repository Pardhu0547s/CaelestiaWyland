// GNOME and apps that use its own notification interface, such as most GNOME apps and
// Flatpaks, hand their notifications to GNOME Shell. This passes them on to Caelestia, which
// takes all others itself, so that they don't show up as GNOME's banners over the shell.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';

const NAME = 'org.freedesktop.Notifications';
const PATH = '/org/freedesktop/Notifications';
const DISMISSED = 2;
const URGENCIES = new Map([[MessageTray.Urgency.LOW, 0], [MessageTray.Urgency.CRITICAL, 2]]);
// Only GNOME Shell itself has these
const ICONS = new Map([['screenshooter-symbolic', 'camera-photo-symbolic']]);
const REQUEST = 'notification-request-banner';
const redirected = new WeakSet(); // stays true when this is turned off and on again

export class Notifications {
    constructor() {
        this._ids = new Map(); // of Caelestia's copies
        this._active = true;
        const self = this;
        const tray = Main.messageTray;
        this._original = tray._onNotificationRequestBanner;
        tray._onNotificationRequestBanner = function (source, notification) {
            if (!self._take(notification))
                self._original.call(this, source, notification);
        };
        // Sources that exist already are connected to the original.
        for (const source of tray.getSources()) {
            const handler = !redirected.has(source) &&
                GObject.signal_handler_find(source, {signalId: REQUEST});
            if (!handler)
                continue;
            redirected.add(source);
            GObject.signal_handler_block(source, handler);
            source.connect(REQUEST, (...args) => tray._onNotificationRequestBanner(...args));
        }
        this._subscriptions = [
            ['ActionInvoked', (id, key) => this._onAction(id, key)],
            ['NotificationClosed', (id, reason) => {
                if (reason === DISMISSED)
                    this._find(id)?.destroy(MessageTray.NotificationDestroyedReason.DISMISSED);
            }],
        ].map(([signal, handler]) => Gio.DBus.session.signal_subscribe(NAME, NAME, signal, PATH, null,
            Gio.DBusSignalFlags.NONE, (_bus, _sender, _path, _iface, _signal, args) => handler(...args.deepUnpack())));
    }

    destroy() {
        this._active = false; // sources may still be connected to the replacement
        delete Main.messageTray._onNotificationRequestBanner;
        for (const id of this._subscriptions)
            Gio.DBus.session.signal_unsubscribe(id);
        for (const notification of this._ids.keys())
            notification.disconnectObject(this);
        this._ids.clear();
    }

    /** Whether Caelestia shows this one, or nobody should. */
    _take(notification) {
        const {source} = notification;
        // These came in through the interface that Caelestia has taken over.
        if (!this._active || source.constructor.name === 'FdoNotificationDaemonSource')
            return false;
        if (notification.acknowledged)
            return true;
        if (!source.policy.showBanners && notification.urgency !== MessageTray.Urgency.CRITICAL)
            return true;
        this._send(notification).catch(e => {
            console.warn(`Caelestia: notification stays with GNOME: ${e.message}`);
            if (this._ids.has(notification))
                this._forget(notification);
            this._original.call(Main.messageTray, source, notification);
        });
        return true;
    }

    async _send(notification) {
        const {source} = notification;
        if (!this._ids.has(notification)) {
            this._ids.set(notification, 0);
            notification.connectObject('destroy', (_n, reason) => {
                const id = this._ids.get(notification);
                this._forget(notification);
                if (id && reason !== MessageTray.NotificationDestroyedReason.EXPIRED)
                    this._call('CloseNotification', new GLib.Variant('(u)', [id])).catch(() => {});
            }, this);
        }
        const body = notification.body ?? '';
        const actions = ['default', ''];
        notification.actions.forEach((action, i) => actions.push(`${i}`, action.label));
        const hints = {
            urgency: new GLib.Variant('y', URGENCIES.get(notification.urgency) ?? 1),
            transient: new GLib.Variant('b', notification.isTransient),
            resident: new GLib.Variant('b', notification.resident),
        };
        const app = source.app?.get_id() ?? source._appId;
        if (app)
            hints['desktop-entry'] = new GLib.Variant('s', app.replace(/\.desktop$/, ''));
        const image = this._iconText(notification.gicon);
        if (image)
            hints['image-path'] = new GLib.Variant('s', image);
        const reply = await this._call('Notify', new GLib.Variant('(susssasa{sv}i)', [
            source.title ?? '', this._ids.get(notification), this._iconText(source.icon),
            notification.title ?? '',
            notification.useBodyMarkup ? body : GLib.markup_escape_text(body, -1),
            actions, hints, -1,
        ]));
        const [id] = reply.deepUnpack();
        if (this._ids.has(notification))
            this._ids.set(notification, id);
        else if (this._active) // gone in the meantime
            await this._call('CloseNotification', new GLib.Variant('(u)', [id]));
    }

    /** Without starting anything: what would start is GNOME's own. */
    _call(method, args) {
        return new Promise((resolve, reject) => {
            Gio.DBus.session.call(NAME, PATH, NAME, method, args, null,
                Gio.DBusCallFlags.NO_AUTO_START, 5000, null, (bus, result) => {
                    try {
                        resolve(bus.call_finish(result));
                    } catch (e) {
                        reject(e);
                    }
                });
        });
    }

    _iconText(icon) {
        if (icon instanceof Gio.ThemedIcon)
            return ICONS.get(icon.get_names()[0]) ?? icon.get_names()[0] ?? '';
        if (icon instanceof Gio.FileIcon)
            return icon.get_file().get_path() ?? '';
        return '';
    }

    _find(id) {
        return [...this._ids].find(([, other]) => other === id)?.[0];
    }

    _forget(notification) {
        notification.disconnectObject(this);
        this._ids.delete(notification);
    }

    _onAction(id, key) {
        const notification = this._find(id);
        if (key === 'default')
            notification?.activate();
        else
            notification?.actions[parseInt(key)]?.activate();
    }
}
